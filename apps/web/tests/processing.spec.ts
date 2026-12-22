import { create, fromBinary, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { expect, test, type Page } from '@playwright/test';
import {
  EntryKind, GetEntryRequestSchema, GetEntryResponseSchema, ListEntriesRequestSchema,
  ListEntriesResponseSchema, ListChangesResponseSchema, ListWorkspacesResponseSchema,
  SetProcessingOptionsRequestSchema, SetProcessingOptionsResponseSchema
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import { GetIndexingStatusResponseSchema } from '../src/lib/gen/arcdos/search/v1/search_pb';

const wire = <D extends DescMessage>(schema: D, data?: MessageInitShape<D>) => ({
  contentType: 'application/proto', body: Buffer.from(toBinary(schema, create(schema, data)))
});
const root = { entryId: 'root', name: '', parentId: '', revision: 'r1', kind: EntryKind.DIRECTORY };
const folder = { ...root, entryId: 'folder', parentId: 'root', name: 'Folder' };
const file = { ...root, entryId: 'file', parentId: 'root', name: 'note.txt', kind: EntryKind.FILE, sizeBytes: 3n };
const child = { ...file, entryId: 'child', parentId: 'folder', name: 'child.txt' };

async function fixture(page: Page) {
  const entries = [root, folder, file, child];
  const local = new Map<string, { indexing: boolean; faces: boolean }>();
  const updates: ReturnType<typeof fromBinary<typeof SetProcessingOptionsRequestSchema>>[] = [];
  let reject = false;
  function metadata(entry: typeof entries[number]) {
    let ancestor = entries.find(item => item.entryId === entry.parentId);
    let parentIndexing = false;
    let parentFaces = false;
    while (ancestor) {
      parentIndexing ||= local.get(ancestor.entryId)?.indexing ?? false;
      parentFaces ||= local.get(ancestor.entryId)?.faces ?? false;
      ancestor = entries.find(item => item.entryId === ancestor?.parentId);
    }
    const own = local.get(entry.entryId);
    return { ...entry, indexingDisabled: parentIndexing || own?.indexing,
      faceMatchingDisabled: parentFaces || own?.faces,
      indexingDisabledByParent: parentIndexing, faceMatchingDisabledByParent: parentFaces };
  }
  await page.route('**/auth/session', route => route.fulfill({ json: { mode: 'disabled', files_enabled: true } }));
  await page.route('**/arcdos.files.v1.WorkspaceService/ListWorkspaces', route => route.fulfill(wire(ListWorkspacesResponseSchema, {
    workspaces: [{ workspaceId: 'primary', name: 'My files', defaultWorkspace: true }]
  })));
  await page.route(/\/arcdos\.(files|search)\.v1\.(FileService|SearchService)\/[A-Za-z]+$/, async route => {
    const body = route.request().postDataBuffer() ?? Buffer.alloc(0);
    switch (new URL(route.request().url()).pathname.split('/').at(-1)) {
      case 'GetEntry': {
        const request = fromBinary(GetEntryRequestSchema, body);
        const entry = entries.find(entry => entry.entryId === request.entryId || entry.name === request.path.at(-1)) ?? root;
        return route.fulfill(wire(GetEntryResponseSchema, { entry: metadata(entry) }));
      }
      case 'ListEntries': {
        const { parentId } = fromBinary(ListEntriesRequestSchema, body);
        const children = entries.filter(entry => entry.parentId === (parentId || root.entryId));
        return route.fulfill(wire(ListEntriesResponseSchema, { entries: children.map(metadata), totalEntries: BigInt(children.length) }));
      }
      case 'ListChanges': return route.fulfill(wire(ListChangesResponseSchema));
      case 'GetIndexingStatus': return route.fulfill(wire(GetIndexingStatusResponseSchema));
      case 'SetProcessingOptions': {
        const request = fromBinary(SetProcessingOptionsRequestSchema, body);
        expect(request.expectedRevision).toBe('r1');
        if (reject) return route.fulfill({ status: 409, json: { code: 'aborted', message: 'The file changed' } });
        updates.push(request);
        const own = local.get(request.entryId) ?? { indexing: false, faces: false };
        if (request.indexingDisabled !== undefined) own.indexing = request.indexingDisabled;
        if (request.faceMatchingDisabled !== undefined) own.faces = request.faceMatchingDisabled;
        local.set(request.entryId, own);
        return route.fulfill(wire(SetProcessingOptionsResponseSchema, { entry: metadata(entries.find(entry => entry.entryId === request.entryId)!) }));
      }
      default: return route.fulfill({ status: 501, json: { code: 'unimplemented' } });
    }
  });
  return { updates, reject: () => { reject = true; } };
}

const menu = (page: Page) => page.getByRole('menu');
async function open(page: Page, name: string) {
  await page.getByRole('button', { name, exact: true }).click({ button: 'right' });
  await expect(menu(page)).toBeVisible();
}

test('toggles indexing and face matching independently and keeps the settings after reload', async ({ page }) => {
  const state = await fixture(page);
  await page.goto('/files/');
  await open(page, 'note.txt');
  await menu(page).getByRole('menuitem', { name: 'Disable indexing', exact: true }).click();
  await expect(page.getByText('Indexing paused. Existing results are kept.', { exact: true })).toBeVisible();
  expect(state.updates[0].indexingDisabled).toBe(true);
  expect(state.updates[0].faceMatchingDisabled).toBeUndefined();
  await open(page, 'note.txt');
  await expect(menu(page).getByRole('menuitem', { name: 'Enable indexing', exact: true })).toBeEnabled();
  await menu(page).getByRole('menuitem', { name: 'Disable face matching', exact: true }).click();
  expect(state.updates[1].faceMatchingDisabled).toBe(true);
  expect(state.updates[1].indexingDisabled).toBeUndefined();
  await page.reload();
  await open(page, 'note.txt');
  await expect(menu(page).getByRole('menuitem', { name: 'Enable face matching', exact: true })).toBeEnabled();
  await menu(page).getByRole('menuitem', { name: 'Enable indexing', exact: true }).click();
  await open(page, 'note.txt');
  await expect(menu(page).getByRole('menuitem', { name: 'Disable indexing', exact: true })).toBeEnabled();
  await expect(menu(page).getByRole('menuitem', { name: 'Enable face matching', exact: true })).toBeEnabled();
});

test('shows inherited folder restrictions and allows an independent file setting', async ({ page }) => {
  await fixture(page);
  await page.goto('/files/');
  await open(page, 'Folder');
  await menu(page).getByRole('menuitem', { name: 'Disable indexing', exact: true }).click();
  await page.goto('/files/Folder/');
  await open(page, 'child.txt');
  await expect(menu(page).getByRole('menuitem', { name: 'Indexing disabled by parent folder', exact: true })).toBeDisabled();
  await menu(page).getByRole('menuitem', { name: 'Disable face matching', exact: true }).click();
  await page.goto('/files/');
  await open(page, 'Folder');
  await menu(page).getByRole('menuitem', { name: 'Enable indexing', exact: true }).click();
  await page.goto('/files/Folder/');
  await open(page, 'child.txt');
  await expect(menu(page).getByRole('menuitem', { name: 'Disable indexing', exact: true })).toBeEnabled();
  await expect(menu(page).getByRole('menuitem', { name: 'Enable face matching', exact: true })).toBeEnabled();
});

test('changes the current folder from its background context menu', async ({ page }) => {
  const state = await fixture(page);
  await page.goto('/files/Folder/');
  await page.locator('.drive-footer').click({ button: 'right' });
  await menu(page).getByRole('menuitem', { name: 'Disable face matching', exact: true }).click();
  expect(state.updates[0].entryId).toBe(folder.entryId);
  await open(page, 'child.txt');
  await expect(menu(page).getByRole('menuitem', { name: 'Face matching disabled by parent folder', exact: true })).toBeDisabled();
});

test('reports a server conflict and preserves the previous processing setting', async ({ page }) => {
  const state = await fixture(page);
  state.reject();
  await page.goto('/files/');
  await open(page, 'note.txt');
  await menu(page).getByRole('menuitem', { name: 'Disable indexing', exact: true }).click();
  await expect(page.getByText('The files changed. Refresh and try again.', { exact: true })).toBeVisible();
  expect(state.updates).toHaveLength(0);
  await open(page, 'note.txt');
  await expect(menu(page).getByRole('menuitem', { name: 'Disable indexing', exact: true })).toBeEnabled();
});
