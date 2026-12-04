import { create, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { expect, test } from '@playwright/test';
import {
  EntryKind, GetEntryResponseSchema, ListEntriesResponseSchema, ListChangesResponseSchema
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import { GetIndexingStatusResponseSchema } from '../src/lib/gen/arcdos/search/v1/search_pb';
import { mockStorageDiscovery } from './storage-fixture';

test.beforeEach(({ page }) => mockStorageDiscovery(page));

const wire = <D extends DescMessage>(schema: D, data?: MessageInitShape<D>) => ({
  contentType: 'application/proto', body: Buffer.from(toBinary(schema, create(schema, data)))
});

for (const layout of ['list', 'grid'] as const) {
  test(`drag-selects ${layout} items and keeps exact totals with selected counts`, async ({ page }) => {
    await page.route('**/auth/session', route => route.fulfill({ json: { mode: 'disabled', files_enabled: true } }));
    await page.route('**/arcdos.files.v1.FileService/GetEntry', route => route.fulfill(wire(GetEntryResponseSchema, {
      entry: { entryId: 'root', revision: 'r1', kind: EntryKind.DIRECTORY }
    })));
    await page.route('**/arcdos.files.v1.FileService/ListEntries', route => route.fulfill(wire(ListEntriesResponseSchema, {
      entries: Array.from({ length: 8 }, (_, index) => ({
        entryId: `fixture-${index}`, parentId: 'root', name: `note-${index}.txt`,
        revision: `r-${index}`, kind: EntryKind.FILE, sizeBytes: 10n
      })), totalEntries: 8n
    })));
    await page.route('**/arcdos.files.v1.FileService/ListChanges', route => route.fulfill(wire(ListChangesResponseSchema)));
    await page.route('**/arcdos.search.v1.SearchService/GetIndexingStatus', route => route.fulfill(wire(GetIndexingStatusResponseSchema)));
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto('/files/');
    await expect(page.getByRole('heading', { name: 'My files', exact: true })).toBeVisible();
    await page.getByRole('button', { name: layout === 'grid' ? 'Grid view' : 'List view', exact: true }).click();
    await expect(page.locator('.drive-footer-details')).toHaveText('8 items');
    const viewport = page.getByRole('region', { name: 'File entries' });
    const bounds = await viewport.boundingBox();
    const first = await page.locator('[data-entry-index="0"]').boundingBox();
    const second = await page.locator('[data-entry-index="1"]').boundingBox();
    if (!bounds || !first || !second) throw new Error('Expected file layout bounds');
    // Start in empty background below the last row, then sweep across the first
    // two cells. Moving native file buttons still uses the existing move gesture.
    await page.mouse.move(bounds.x + bounds.width - 4, bounds.y + bounds.height - 8);
    await page.mouse.down();
    await page.mouse.move(first.x + 5, first.y + 5, { steps: 8 });
    await expect(page.locator('.selection-rectangle')).toBeVisible();
    await page.mouse.up();
    const selected = page.getByRole('checkbox', { checked: true });
    expect(await selected.count()).toBeGreaterThanOrEqual(2);
    await expect(page.locator('.drive-footer-details')).toHaveText(/8 items \(\d+ selected\)/);
    await expect(page.locator('.selection-rectangle')).toHaveCount(0);
    // A blank click clears the selection without opening a preview drawer.
    await page.mouse.click(bounds.x + bounds.width - 4, bounds.y + bounds.height - 8);
    await expect(page.getByRole('checkbox', { checked: true })).toHaveCount(0);
    await expect(page.locator('.drive-footer-details')).toHaveText('8 items');
    await expect(page.getByRole('complementary', { name: /^note-/ })).toHaveCount(0);
  });
}
