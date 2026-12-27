import { samplePdf } from './sample-pdf';
import { createHash } from 'node:crypto';
import { readFile } from 'node:fs/promises';
import { create, fromBinary, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { TimestampSchema } from '@bufbuild/protobuf/wkt';
import { expect, test, type Locator, type Page } from '@playwright/test';
import { mockStorageDiscovery } from './storage-fixture';

test.use({ launchOptions: { args: ['--enable-unsafe-swiftshader'] } });
test.beforeEach(({ page }) => mockStorageDiscovery(page));
import {
  DeleteTrashEntryRequestSchema, DeleteTrashEntryResponseSchema, ListTrashRequestSchema, ListTrashResponseSchema,
  EntryKind, EntrySchema, GetEntryRequestSchema, GetEntryResponseSchema, ListChangesResponseSchema,
  ListEntriesRequestSchema, ListEntriesResponseSchema, CopyEntryRequestSchema, CopyEntryResponseSchema,
  MoveEntryRequestSchema, MoveEntryResponseSchema, TrashEntryRequestSchema, TrashEntryResponseSchema
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import {
  CaptionWorkerStatus, FaceWorkerStatus, GetImageNeighborsRequestSchema, GetImageNeighborsResponseSchema, GetIndexingStatusResponseSchema,
  GetPhotoFacesRequestSchema, GetPhotoFacesResponseSchema,
  ListVectorFilesRequestSchema, ListVectorFilesResponseSchema,
  SearchFilesRequestSchema, SearchFilesResponseSchema, SetTagsRequestSchema, SetTagsResponseSchema,
  SetImageTopicsRequestSchema, SetImageTopicsResponseSchema, SetPhotoPeopleRequestSchema,
  SetPhotoPeopleResponseSchema, UpdatePhotoFaceRequestSchema, UpdatePhotoFaceResponseSchema,
  VectorSpace, type SearchFilesRequest
} from '../src/lib/gen/arcdos/search/v1/search_pb';

const searchRpc = '**/arcdos.search.v1.SearchService/SearchFiles';
const indexingRpc = '**/arcdos.search.v1.SearchService/GetIndexingStatus';
const tagsRpc = '**/arcdos.search.v1.SearchService/SetTags';
const root = create(EntrySchema, { entryId: 'root', revision: 'root-r1', kind: EntryKind.DIRECTORY });
const folder = create(EntrySchema, {
  entryId: 'fixture-folder', parentId: root.entryId, revision: 'folder-r1', name: 'Field notes', kind: EntryKind.DIRECTORY
});
const file = create(EntrySchema, {
  entryId: 'fixture-file', parentId: folder.entryId, revision: 'file-r1', name: 'report.txt', kind: EntryKind.FILE, sizeBytes: 9n
});
const folderUrl = '/files/Field%20notes';
const fileUrl = `${folderUrl}/${file.name}`;

const wire = <Descriptor extends DescMessage>(schema: Descriptor, data?: MessageInitShape<Descriptor>) => ({
  contentType: 'application/proto',
  body: Buffer.from(toBinary(schema, create(schema, data)))
});

async function mockWorkspace(page: Page, baseURL: string) {
  await page.context().addCookies([{
    name: 'arcdos_search_fixture', value: 'test-session', url: baseURL, httpOnly: true, sameSite: 'Lax'
  }]);
  await page.route('**/auth/session', (route) => route.fulfill({
    json: { mode: 'cloudflare', user: { name: 'Test member', roles: ['member'] } }
  }));
  await page.route('**/arcdos.files.v1.FileService/GetEntry', (route) => {
    const request = fromBinary(GetEntryRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    const path = request.path.join('/');
    return route.fulfill(wire(GetEntryResponseSchema, {
      entry: request.entryId === file.entryId || path === `${folder.name}/${file.name}` ? file
        : request.entryId === folder.entryId || path === folder.name ? folder : root
    }));
  });
  await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) => {
    const request = fromBinary(ListEntriesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    return route.fulfill(wire(ListEntriesResponseSchema, { entries: request.parentId === folder.entryId ? [file] : [] }));
  });
  await page.route('**/arcdos.files.v1.FileService/ListChanges', (route) => route.fulfill(wire(ListChangesResponseSchema)));
  await page.route(indexingRpc, (route) => route.fulfill(wire(GetIndexingStatusResponseSchema)));
  await page.route('**/api/files/v1/fixture-file/content', (route) => route.fulfill({
    body: 'synthetic', contentType: 'text/plain'
  }));
}

test('Clean trash confirms the whole paged bin and deletes only confirmed revisions', async ({ page, baseURL }) => {
  await mockWorkspace(page, baseURL!);
  const items = ['first.txt', 'second.txt'].map(name => ({
    ...file, entryId: name, name, revision: `rev-${name}`, trashed: true
  }));
  const deleted: string[] = [];
  await page.route('**/arcdos.files.v1.FileService/ListTrash', route => {
    const { pageToken } = fromBinary(ListTrashRequestSchema, route.request().postDataBuffer()!);
    const available = items.filter(item => !deleted.includes(item.entryId));
    return route.fulfill(wire(ListTrashResponseSchema, {
      entries: pageToken ? available.slice(1) : available.slice(0, 1),
      nextPageToken: !pageToken && available.length > 1 ? 'second' : '',
      totalEntries: BigInt(available.length)
    }));
  });
  await page.route('**/arcdos.files.v1.FileService/DeleteTrashEntry', route => {
    const item = fromBinary(DeleteTrashEntryRequestSchema, route.request().postDataBuffer()!);
    expect(item.expectedRevision).toBe(`rev-${item.entryId}`);
    deleted.push(item.entryId);
    return route.fulfill(wire(DeleteTrashEntryResponseSchema));
  });
  await page.goto('/files/?view=trash');
  const clean = page.getByRole('button', { name: 'Clean trash', exact: true });
  await clean.click();
  const dialog = page.getByRole('dialog', { name: 'Clean trash?' });
  await expect(dialog).toContainText('Permanently delete 2 items');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  expect(deleted).toEqual([]);
  await clean.click();
  await dialog.getByRole('button', { name: 'Delete permanently' }).click();
  await expect(clean).toBeDisabled();
  await expect(dialog).toHaveCount(0);
  expect(deleted).toEqual(['first.txt', 'second.txt']);
});

test('rubbish-bin context menu deletes only the confirmed selection or right-clicked item', async ({ page, baseURL }) => {
  await mockWorkspace(page, baseURL!);
  const items = ['one.txt', 'two.txt', 'three.txt', 'keep.txt'].map(name => ({
    ...file, entryId: name, name, revision: `rev-${name}`, trashed: true
  }));
  const deleted: string[] = [];
  await page.route('**/arcdos.files.v1.FileService/ListTrash', route =>
    route.fulfill(wire(ListTrashResponseSchema, { entries: items.filter(item => !deleted.includes(item.entryId)) })));
  await page.route('**/arcdos.files.v1.FileService/DeleteTrashEntry', route => {
    const { entryId, expectedRevision } = fromBinary(DeleteTrashEntryRequestSchema, route.request().postDataBuffer()!);
    expect(expectedRevision).toBe(`rev-${entryId}`);
    deleted.push(entryId);
    return route.fulfill(wire(DeleteTrashEntryResponseSchema));
  });
  await page.goto('/files/?view=trash');
  const row = (name: string) => page.getByRole('button', { name, exact: true });
  const action = page.getByRole('menuitem', { name: 'Delete permanently', exact: true });
  const dialog = page.getByRole('dialog', { name: 'Delete permanently?' });
  const confirm = dialog.getByRole('button', { name: 'Delete permanently' });

  await row('one.txt').click();
  await row('two.txt').click({ modifiers: ['ControlOrMeta'] });
  await row('one.txt').click({ button: 'right' });
  await action.click();
  await expect(dialog).toContainText('2 selected items');
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  expect(deleted).toEqual([]);

  await row('three.txt').click({ button: 'right' });
  await action.click();
  await expect(dialog).toContainText('“three.txt”');
  await confirm.click();
  await expect(dialog).toHaveCount(0);
  expect(deleted).toEqual(['three.txt']);

  await row('one.txt').click();
  await row('two.txt').click({ modifiers: ['ControlOrMeta'] });
  await row('two.txt').click({ button: 'right' });
  await action.click();
  await expect(dialog).toContainText('2 selected items');
  await confirm.click();
  await expect(dialog).toHaveCount(0);
  expect(deleted).toEqual(['three.txt', 'one.txt', 'two.txt']);
  await expect(row('keep.txt')).toBeVisible();
});

for (const width of [1280, 390]) {
  test(`rubbish bin shows a permanent delete button at ${width}px`, async ({ page, baseURL }) => {
    await page.setViewportSize({ width, height: 844 });
    await mockWorkspace(page, baseURL!);
    const items = ['discard.txt', 'keep.txt'].map(name => ({
      ...file, entryId: name, name, revision: `rev-${name}`, trashed: true
    }));
    const deleted: string[] = [];
    await page.route('**/arcdos.files.v1.FileService/ListTrash', route =>
      route.fulfill(wire(ListTrashResponseSchema, { entries: items.filter(item => !deleted.includes(item.entryId)) })));
    await page.route('**/arcdos.files.v1.FileService/DeleteTrashEntry', route => {
      const { entryId, expectedRevision } = fromBinary(DeleteTrashEntryRequestSchema, route.request().postDataBuffer()!);
      expect(expectedRevision).toBe('rev-discard.txt');
      deleted.push(entryId);
      return route.fulfill(wire(DeleteTrashEntryResponseSchema));
    });
    await page.goto('/files/?view=trash');
    const button = page.getByRole('group', { name: 'Rubbish bin actions' }).getByRole('button', { name: 'Delete permanently' });
    await expect(button).toBeInViewport();
    await expect(button).toBeDisabled();
    await page.getByRole('button', { name: 'discard.txt', exact: true }).click();
    await button.click();
    const dialog = page.getByRole('dialog', { name: 'Delete permanently?' });
    await expect(dialog).toContainText('“discard.txt”');
    expect(deleted).toEqual([]);
    await dialog.getByRole('button', { name: 'Delete permanently' }).click();
    await expect(dialog).toHaveCount(0);
    expect(deleted).toEqual(['discard.txt']);
    await expect(page.getByRole('button', { name: 'keep.txt', exact: true })).toBeVisible();
  });
}

async function openSearch(page: Page) {
  await page.getByRole('searchbox', { name: 'Search workspace', exact: true }).click();
  return page.getByRole('dialog', { name: 'Search workspace' });
}

async function setPhotoFilter(page: Page, name: string, value: string) {
  await page.getByRole('button', { name: 'Photo filters', exact: true }).click();
  await page.getByRole('combobox', { name, exact: true }).selectOption(value);
  await page.getByRole('button', { name: 'Close photo filters', exact: true }).click();
}

test('shows spinners and automatically loads pages through an empty folder filter', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const firstPage = Promise.withResolvers<void>();
  const secondPage = Promise.withResolvers<void>();
  await page.route('**/arcdos.files.v1.FileService/ListEntries', async (route) => {
    const request = fromBinary(ListEntriesRequestSchema, route.request().postDataBuffer()!);
    if (!request.pageToken) {
      await firstPage.promise;
      return route.fulfill(wire(ListEntriesResponseSchema, {
        entries: Array.from({ length: 60 }, (_, index) => ({ ...file, entryId: `note-${index}`, name: `note-${index}.txt` })),
        nextPageToken: 'second'
      }));
    }
    if (request.pageToken === 'second') {
      await secondPage.promise;
      return route.fulfill(wire(ListEntriesResponseSchema, { entries: [file], nextPageToken: 'third' }));
    }
    return route.fulfill(wire(ListEntriesResponseSchema, {
      entries: [{ ...file, entryId: 'target', name: 'target.txt' }]
    }));
  });

  try {
    await page.goto('/files/');
    await expect(page.getByRole('status', { name: 'Loading files', exact: true })).toBeVisible();
    firstPage.resolve();
    await expect(page.getByRole('button', { name: 'note-0.txt', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'Load more', exact: true })).toHaveCount(0);
    await page.getByRole('searchbox', { name: 'Filter files' }).fill('target');
    const spinner = page.getByRole('status', { name: 'Loading more files', exact: true });
    await expect(spinner).toBeVisible();
    secondPage.resolve();
    await expect(page.getByRole('button', { name: 'target.txt', exact: true })).toBeVisible();
    await expect(spinner).toHaveCount(0);
  } finally {
    firstPage.resolve();
    secondPage.resolve();
  }
});

test('browses photos across folders, combines filters, and corrects people labels', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const bicycle = { ...file, entryId: 'bike-photo', name: 'first.jpg' };
  const lake = { ...file, entryId: 'lake-photo', name: 'second.png' };
  const other = { ...file, entryId: 'other-photo', name: 'third.webp' };
  const tokens: string[] = [];
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) => {
    const request = fromBinary(ListVectorFilesRequestSchema, route.request().postDataBuffer()!);
    expect(request.photosOnly).toBe(true);
    tokens.push(request.pageToken);
    return route.fulfill(wire(ListVectorFilesResponseSchema, !request.pageToken ? {
      files: [{ entry: bicycle, path: 'Trips/first.jpg', imageTopic: 'cycling', photoPeople: ['Maya'] }],
      nextPageToken: 'cursor-1'
    } : request.pageToken === 'cursor-1' ? { nextPageToken: 'cursor-2' } : { files: [
      { entry: lake, path: 'Other/second.png', imageTopic: 'lake', photoPeople: ['Maya'] },
      { entry: other, path: 'third.webp', imageTopic: 'cycling', photoPeople: ['Luna'] },
      { entry: file, path: 'report.txt' }
    ] }));
  });
  await page.route(searchRpc, (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer()!);
    expect(request.semanticEnabled).toBe(true);
    expect(request.filters?.extensions).toContain('png');
    return route.fulfill(wire(SearchFilesResponseSchema, {
      hits: request.query === 'blue water' ? [{ entry: lake, path: 'Other/second.png' }] : []
    }));
  });
  await page.route('**/arcdos.search.v1.SearchService/SetPhotoPeople', (route) => {
    const request = fromBinary(SetPhotoPeopleRequestSchema, route.request().postDataBuffer()!);
    expect(request.entryId).toBe(bicycle.entryId);
    expect(request.expectedRevision).toBe(bicycle.revision);
    expect(request.people).toEqual(['Luna']);
    return route.fulfill(wire(SetPhotoPeopleResponseSchema, { people: request.people }));
  });
  await page.goto('/files/');
  await page.getByRole('navigation', { name: 'Workspace' }).getByRole('button', { name: 'Photos' }).click();
  await expect(page).toHaveURL(/view=photos/);
  const gallery = page.getByRole('region', { name: 'Photo gallery' });
  const footer = page.locator('.drive-footer');
  await expect(footer.getByText('3 photos', { exact: true })).toBeVisible();
  expect(tokens).toEqual(['', 'cursor-1', 'cursor-2']);
  const query = page.getByRole('searchbox', { name: 'Search photos', exact: true });
  await expect(page.locator('.drive-top').getByRole('searchbox', { name: 'Search photos', exact: true })).toBeVisible();
  await expect(page.locator('.drive-heading')).toHaveCount(0);
  const match = page.getByRole('button', { name: 'Match image content', exact: true });
  await expect(match).toHaveAttribute('aria-pressed', 'true');
  await query.fill('blue water');
  await expect(gallery.getByRole('button', { name: 'second.png', exact: true })).toBeVisible();
  await expect(footer.getByText('1 photo', { exact: true })).toBeVisible();
  await query.clear();
  await match.click();
  await expect(match).toHaveAttribute('aria-pressed', 'false');
  await setPhotoFilter(page, 'Category', 'topic:cycling');
  await setPhotoFilter(page, 'People and pets', 'maya');
  await expect(footer.getByText('1 photo', { exact: true })).toBeVisible();
  await gallery.getByRole('button', { name: 'first.jpg', exact: true }).dblclick();
  const preview = page.getByRole('dialog', { name: 'first.jpg' });
  await preview.getByRole('button', { name: 'Edit people and pets' }).click();
  await preview.getByRole('textbox', { name: 'People and pets' }).fill('Luna');
  await preview.getByRole('button', { name: 'Save names' }).click();
  await expect(preview.getByText('Luna', { exact: true })).toBeVisible();
  await preview.getByRole('button', { name: 'Close preview' }).click();
  await expect(gallery.getByText('No photos match these filters.')).toBeVisible();
  await setPhotoFilter(page, 'People and pets', 'luna');
  await setPhotoFilter(page, 'Format', 'jpg');
  await expect(footer.getByText(/^1 photo/)).toBeVisible();
  await expect(gallery.getByRole('button', { name: 'first.jpg', exact: true })).toBeVisible();

  await page.setViewportSize({ width: 320, height: 720 });
  const nav = page.getByRole('navigation', { name: 'Workspace', exact: true });
  const menu = page.getByRole('button', { name: 'Workspace menu', exact: true });
  await expect(nav).toBeHidden();
  await menu.click();
  await expect(nav.getByRole('button', { name: 'My files', exact: true })).toBeVisible();
  await nav.getByRole('button', { name: 'My files', exact: true }).click();
  await expect(nav).toBeHidden();
  await menu.click();
  await nav.getByRole('button', { name: 'Photos', exact: true }).click();
  await expect(query).toBeVisible();
  await page.keyboard.press('Control+k');
  await expect(query).toBeFocused();
  await page.getByRole('button', { name: 'Photo filters', exact: true }).click();
  await expect(page.getByRole('combobox', { name: 'Media type', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Close photo filters', exact: true }).click();
  await expect(query).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBe(320);
});

test('shows photo placeholders immediately and preserves the vault badge', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const png = await readFile(new URL('./fixtures/graph-photo.png', import.meta.url));
  const shared = { ...file, entryId: 'ordered-first', name: '01-shared.png', sizeBytes: BigInt(png.length) };
  const vaulted = { ...shared, entryId: 'ordered-second', name: '02-vaulted.png', hidden: true };
  const listing = Promise.withResolvers<void>();
  const secondStarted = Promise.withResolvers<void>();
  const secondImage = Promise.withResolvers<void>();
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', async (route) => {
    await listing.promise;
    await route.fulfill(wire(ListVectorFilesResponseSchema, {
      files: [
        { entry: shared, path: shared.name, captureDate: '2026-03-02' },
        { entry: vaulted, path: vaulted.name, captureDate: '2026-03-01' }
      ]
    }));
  });
  await page.route('**/api/files/v1/ordered-*/content', async (route) => {
    if (route.request().url().endsWith('/ordered-second/content')) {
      secondStarted.resolve();
      await secondImage.promise;
    }
    await route.fulfill({ contentType: 'image/png', body: png });
  });

  try {
    await page.goto('/files/?view=photos');
    const gallery = page.getByRole('region', { name: 'Photo gallery' });
    await expect(gallery).toHaveAttribute('aria-busy', 'true');
    await expect(gallery.locator('.photo-loading-grid')).toHaveCount(0);
    listing.resolve();
    const sharedTile = gallery.getByRole('button', { name: shared.name, exact: true });
    const vaultedTile = gallery.getByRole('button', { name: vaulted.name, exact: true });
    await secondStarted.promise;
    await expect(sharedTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
    await expect(vaultedTile).toBeVisible();
    await expect(vaultedTile.locator('img')).toHaveCount(0);
    const before = await sharedTile.boundingBox();
    secondImage.resolve();
    await expect(vaultedTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
    expect(await sharedTile.boundingBox()).toEqual(before);
    await expect(vaultedTile).toHaveAccessibleDescription('Hidden');
    await expect(sharedTile).not.toHaveAccessibleDescription('Hidden');
    const borderImage = await vaultedTile.locator('.entry-icon')
      .evaluate((thumbnail) => getComputedStyle(thumbnail, '::after').borderImageSource);
    expect(borderImage).toBe('none');
  } finally {
    listing.resolve();
    secondImage.resolve();
  }
});

for (const view of ['file grid', 'Photos']) {
  test(`loads later thumbnails in ${view} while an earlier file is stalled and ignores the retired loading preference`, async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await mockWorkspace(page, baseURL);
    await page.addInitScript(() => localStorage.setItem('arcdos.ordered-thumbnails', 'true'));
    const png = await readFile(new URL('./fixtures/graph-photo.png', import.meta.url));
    const first = { ...file, entryId: 'parallel-first', name: '01-slow.png', sizeBytes: BigInt(png.length) };
    const ready = Array.from({ length: 5 }, (_, index) => ({
      ...first, entryId: `parallel-ready-${index}`, name: `0${index + 2}-ready.png`
    }));
    const later = ready.at(-1)!;
    const firstImage = Promise.withResolvers<void>();
    await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) =>
      route.fulfill(wire(ListEntriesResponseSchema, { entries: [first, ...ready] })));
    await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
      route.fulfill(wire(ListVectorFilesResponseSchema, {
        files: [first, ...ready].map((entry) => ({ entry, path: entry.name }))
      })));
    await page.route('**/api/files/v1/parallel-*/content', async (route) => {
      if (route.request().url().endsWith('/parallel-first/content')) await firstImage.promise;
      await route.fulfill({ contentType: 'image/png', body: png });
    });

    try {
      await page.goto('/files/');
      const settings = page.getByRole('button', { name: 'Settings', exact: true });
      const dialog = page.getByRole('dialog', { name: 'Settings' });
      await settings.click();
      await expect(dialog.getByLabel('Thumbnail loading')).toHaveCount(0);
      await dialog.getByRole('button', { name: 'Done' }).click();
      if (view === 'Photos') {
        await page.getByRole('navigation', { name: 'Workspace' }).getByRole('button', { name: 'Photos' }).click();
      } else {
        await page.getByRole('button', { name: 'Grid view', exact: true }).click();
      }
      const gallery = page.getByRole('region', { name: view === 'Photos' ? 'Photo gallery' : 'File entries' });
      const firstTile = gallery.getByRole('button', { name: first.name, exact: true });
      const laterTile = gallery.getByRole('button', { name: later.name, exact: true });
      // More than four files finish while the first request still occupies a worker.
      await expect(laterTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
      await expect(firstTile).toBeVisible();
      await expect(firstTile.locator('img')).toHaveCount(0);
      firstImage.resolve();
      await expect(firstTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
      await expect(laterTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
    } finally {
      firstImage.resolve();
    }
  });
}

for (const view of ['file grid', 'Photos']) {
  test(`preloads nearby thumbnails and reuses them after scrolling in ${view}`, async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await mockWorkspace(page, baseURL);
    await page.setViewportSize({ width: 1280, height: 800 });
    const png = await readFile(new URL('./fixtures/graph-photo.png', import.meta.url));
    const images = Array.from({ length: 140 }, (_, index) => {
      const entryId = `buffer-${String(index).padStart(3, '0')}`;
      return { ...file, parentId: root.entryId, entryId, name: `${entryId}.png`, sizeBytes: BigInt(png.length) };
    });
    await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) =>
      route.fulfill(wire(ListEntriesResponseSchema, { entries: images })));
    await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
      route.fulfill(wire(ListVectorFilesResponseSchema, {
        files: images.map((entry) => ({ entry, path: entry.name, captureDate: '2026-03-01' }))
      })));
    const requests = new Map<string, number>();
    await page.route('**/api/files/v1/buffer-*/thumbnail', (route) => route.fulfill({ status: 404 }));
    await page.route('**/api/files/v1/buffer-*/content', (route) => {
      const entryId = new URL(route.request().url()).pathname.split('/').at(-2)!;
      requests.set(entryId, (requests.get(entryId) ?? 0) + 1);
      return route.fulfill({ contentType: 'image/png', body: png });
    });

    await page.goto(view === 'Photos' ? '/files/?view=photos' : '/files/');
    if (view === 'file grid') await page.getByRole('button', { name: 'Grid view', exact: true }).click();
    const viewport = page.getByRole('region', { name: 'File entries' });
    const first = images[0];
    const last = images.at(-1)!;
    const firstImage = viewport.getByRole('button', { name: first.name, exact: true }).locator('img');
    const lastImage = viewport.getByRole('button', { name: last.name, exact: true }).locator('img');
    await expect(firstImage).toHaveJSProperty('naturalWidth', 32);
    const firstUrl = (await firstImage.getAttribute('src'))!;
    await expect.poll(() => viewport.evaluate((element) => {
      const bottom = element.getBoundingClientRect().bottom;
      return [...element.querySelectorAll('img')].some((image) =>
        image.naturalWidth > 0 && image.getBoundingClientRect().top > bottom + 12);
    })).toBe(true);
    expect(requests.has(last.entryId)).toBe(false);

    await expect.poll(async () => {
      await viewport.evaluate((element) => { element.scrollTop = element.scrollHeight; });
      return lastImage.evaluateAll((images) => images.some((image) => (image as HTMLImageElement).naturalWidth > 0));
    }, { timeout: 15_000 }).toBe(true);
    await expect(firstImage).toHaveCount(0);
    await viewport.evaluate((element) => { element.scrollTop = 0; });
    await expect(firstImage).toHaveAttribute('src', firstUrl);
    await expect(firstImage).toHaveJSProperty('naturalWidth', 32);
    expect(requests.get(first.entryId)).toBe(1);
  });
}

test('lays out Photos by day at their original ratios and reveals dates while using the scrollbar', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const landscape = Buffer.from(
    'iVBORw0KGgoAAAANSUhEUgAAADAAAAAYCAIAAAAzn+mLAAAAMUlEQVR4nO3OQQ0AMAgEMHRhEDfTOBccjyYV0Op5p1R8ICQkJJQeCAkJCaUHQkJCyz6fT3PbxYG1+gAAAABJRU5ErkJggg==',
    'base64'
  );
  const clip = await readFile(new URL('./fixtures/graph-movie.webm', import.meta.url));
  const modifiedAt = (month: number) => create(TimestampSchema, {
    seconds: BigInt(Date.UTC(2026, month, 15, 12) / 1000), nanos: 0
  });
  const photos = Array.from({ length: 30 }, (_, index) => ({
    ...file, entryId: `gallery-${index}`, name: `picture-${index}.png`,
    modifiedAt: modifiedAt(11 - index), sizeBytes: BigInt(landscape.length)
  }));
  const movie = {
    ...file, entryId: 'gallery-clip', name: 'movie.webm', modifiedAt: modifiedAt(11), sizeBytes: BigInt(clip.length)
  };
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
    route.fulfill(wire(ListVectorFilesResponseSchema, {
      files: [...photos.toReversed(), movie].map((entry) => ({ entry, path: entry.name }))
    })));
  await page.route('**/api/files/v1/gallery-*/content', (route) => route.request().url().includes('gallery-clip/')
    ? route.fulfill({ contentType: 'video/webm', body: clip })
    : route.fulfill({ contentType: 'image/png', body: landscape }));

  await page.goto('/files/?view=photos');
  const gallery = page.getByRole('region', { name: 'Photo gallery' });
  const newest = gallery.getByRole('button', { name: 'picture-0.png', exact: true });
  const nextDay = gallery.getByRole('button', { name: 'picture-1.png', exact: true });
  const video = gallery.getByRole('button', { name: 'movie.webm', exact: true });
  await expect(newest.locator('img')).toHaveJSProperty('naturalWidth', 48);
  await expect(video.locator('img')).toHaveJSProperty('naturalWidth', 32);
  await expect(video.locator('.entry-play')).toBeVisible();
  await expect(gallery.getByText('picture-0.png', { exact: true })).toHaveCount(0);
  await expect.poll(async () => {
    const bounds = await newest.boundingBox();
    return bounds ? bounds.width / bounds.height : 0;
  }).toBeCloseTo(2, 1);
  const pictureBounds = (await newest.boundingBox())!;
  const videoBounds = (await video.boundingBox())!;
  const secondBounds = (await nextDay.boundingBox())!;
  expect(pictureBounds.width / pictureBounds.height).toBeCloseTo(2, 1);
  expect(videoBounds.width / videoBounds.height).toBeCloseTo(1, 1);
  expect(videoBounds.y).toBeCloseTo(pictureBounds.y, 0);
  expect(secondBounds.y).toBeGreaterThanOrEqual(pictureBounds.y + pictureBounds.height);

  const scrollbar = gallery.getByRole('scrollbar', { name: 'Photos by date' });
  await expect(scrollbar).toBeVisible();
  const viewport = gallery.getByRole('region', { name: 'File entries' });
  const oldest = gallery.getByRole('button', { name: 'picture-29.png', exact: true });
  await expect.poll(async () => {
    await viewport.evaluate((element) => { element.scrollTop = element.scrollHeight; });
    return oldest.count();
  }).toBe(1);
  await viewport.evaluate((element) => { element.scrollTop = 0; });
  await expect(scrollbar).not.toHaveAttribute('aria-valuetext', /.+/);
  const bounds = (await scrollbar.boundingBox())!;
  const x = bounds.x + bounds.width / 2;
  const y = bounds.y + 12;
  await page.mouse.move(x, y);
  await expect(scrollbar).toHaveAttribute('aria-valuetext', /2026/);
  await expect(scrollbar.getByText(/2025/)).toBeVisible();
  await page.mouse.down();
  await page.mouse.move(x - 70, bounds.y + bounds.height - 16, { steps: 8 });
  await expect(scrollbar).not.toHaveAttribute('aria-valuenow', '0');
  await expect(scrollbar).toHaveAttribute('aria-valuetext', /2024/);
  await page.mouse.up();
  await expect(scrollbar).not.toHaveAttribute('aria-valuetext', /.+/);
});

test('plays muted video previews on hover and remembers when they are disabled', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const clip = await readFile(new URL('./fixtures/graph-movie.webm', import.meta.url));
  const entry = {
    ...file, parentId: root.entryId, entryId: 'hover-movie', name: 'hover-movie.webm', sizeBytes: BigInt(clip.length)
  };
  await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) =>
    route.fulfill(wire(ListEntriesResponseSchema, { entries: [entry] })));
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files: [{ entry, path: entry.name }] })));
  await page.route('**/api/files/v1/hover-movie/content', (route) =>
    route.fulfill({ contentType: 'video/webm', body: clip }));
  await page.addInitScript(() => {
    document.addEventListener('playing', (event) => {
      if (event.target instanceof HTMLVideoElement && event.target.matches('.video-hover-preview')) {
        event.target.dataset.playback = event.target.muted ? 'muted' : 'audible';
      }
    }, true);
  });

  await page.goto('/files/?view=photos');
  const photoTile = page.getByRole('region', { name: 'Photo gallery' }).getByRole('button', { name: entry.name });
  const preview = photoTile.locator('video');
  await expect(photoTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
  await expect(preview).toHaveCount(0);
  await photoTile.hover();
  await expect(preview).toHaveAttribute('data-playback', 'muted');
  await expect(preview).not.toHaveAttribute('src', /.+/);
  await expect(photoTile.locator('.entry-play')).toBeVisible();
  await page.mouse.move(1, 1);
  await expect(preview).toHaveCount(0);

  await page.goto('/files/');
  await page.getByRole('button', { name: 'Grid view', exact: true }).click();
  const fileTile = page.getByRole('list', { name: 'Files and folders' }).getByRole('button', { name: entry.name });
  await expect(fileTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
  await fileTile.hover();
  await expect(fileTile.locator('video')).toHaveAttribute('data-playback', 'muted');
  await page.mouse.move(1, 1);
  await expect(fileTile.locator('video')).toHaveCount(0);

  const settings = page.getByRole('button', { name: 'Settings', exact: true });
  const dialog = page.getByRole('dialog', { name: 'Settings' });
  const toggle = dialog.getByRole('switch', { name: 'Play video previews on hover' });
  await settings.click();
  await expect(toggle).toBeChecked();
  await toggle.click();
  await dialog.getByRole('button', { name: 'Done' }).click();
  await page.goto('/files/?view=photos');
  await expect(photoTile.locator('img')).toHaveJSProperty('naturalWidth', 32);
  await photoTile.hover();
  await expect(preview).toHaveCount(0);
  await settings.click();
  await expect(toggle).not.toBeChecked();
});

async function mockLargeGalleryMovie(page: Page) {
  // An H.264 color clip with its movie atom after the samples. Inserting a free atom keeps
  // sample offsets intact and exercises the first-frame decode with real tail byte ranges.
  const clip = await readFile(new URL('./fixtures/gallery-movie.mp4', import.meta.url));
  const moov = clip.lastIndexOf('moov') - 4;
  expect(moov).toBeGreaterThan(0);
  expect(clip.readUInt32BE(moov)).toBe(clip.length - moov);
  const padding = Buffer.alloc(9 * 1024 * 1024);
  padding.writeUInt32BE(padding.length);
  padding.write('free', 4);
  const movie = Buffer.concat([clip.subarray(0, moov), padding, clip.subarray(moov)]);
  const entry = {
    ...file, entryId: 'large-gallery-movie', name: 'camera-export.mov',
    sizeBytes: BigInt(movie.length)
  };
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files: [{ entry, path: entry.name }] })));
  const ranges: { start: number; end: number }[] = [];
  await page.route('**/api/files/v1/large-gallery-movie/content', (route) => {
    const range = /^bytes=(\d*)-(\d*)$/.exec(route.request().headers().range ?? '');
    const type = 'video/quicktime';
    const headers = { 'Accept-Ranges': 'bytes' };
    if (!range) return route.fulfill({ contentType: type, headers, body: movie });
    const start = range[1] ? Number(range[1]) : Math.max(0, movie.length - Number(range[2]));
    const end = range[1] && range[2] ? Math.min(Number(range[2]), movie.length - 1) : movie.length - 1;
    if (start > end) {
      return route.fulfill({ status: 416, headers: { ...headers, 'Content-Range': `bytes */${movie.length}` } });
    }
    ranges.push({ start, end });
    return route.fulfill({
      status: 206, contentType: type, headers: { ...headers, 'Content-Range': `bytes ${start}-${end}/${movie.length}` },
      body: movie.subarray(start, end + 1)
    });
  });

  return { entry, ranges };
}

for (const transferStreams of [true, false]) {
  const transferMode = transferStreams ? 'with' : 'without';
  test(`shows a Photos thumbnail for a large movie with metadata at the end ${transferMode} transferable streams`, async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await mockWorkspace(page, baseURL);
    if (!transferStreams) {
      await page.addInitScript(() => {
        const postMessage = MessagePort.prototype.postMessage;
        MessagePort.prototype.postMessage = function (message: unknown, options?: Transferable[] | StructuredSerializeOptions) {
          const transfer = Array.isArray(options) ? options : options?.transfer;
          if (transfer?.some((item) => item instanceof ReadableStream)) {
            throw new DOMException('Stream cannot be transferred', 'DataCloneError');
          }
          Reflect.apply(postMessage, this, [message, options]);
        };
      });
    }
    const { entry, ranges } = await mockLargeGalleryMovie(page);
    await page.goto('/files/?view=photos');
    const gallery = page.getByRole('region', { name: 'Photo gallery' });
    const tile = gallery.getByRole('button', { name: entry.name, exact: true });
    await expect(tile.locator('img')).toHaveJSProperty('naturalWidth', 48, { timeout: 12_000 });
    await expect(tile.locator('img')).toHaveJSProperty('naturalHeight', 32);
    expect(ranges.some(({ start }) => start > 8 * 1024 * 1024)).toBe(true);
    expect(ranges.reduce((total, { start, end }) => total + end - start + 1, 0)).toBeLessThan(4 * 1024 * 1024);
  });
}

test.describe('Photos capture days', () => {
  test.use({ locale: 'en-US', timezoneId: 'America/Los_Angeles' });

  test('groups by capture date and selects every filtered item in a day', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await mockWorkspace(page, baseURL);
    const time = (value: string) => create(TimestampSchema, { seconds: BigInt(Date.parse(value) / 1000) });
    const photo = (entryId: string, name: string, captureDate: string, modified: string) => ({
      entry: { ...file, entryId, name, modifiedAt: time(modified) }, path: name, captureDate
    });
    const after = photo('later-photo', 'later.jpg', '2024-06-08', '2020-01-01T12:00:00Z');
    const fallback = photo('fallback-photo', 'fallback.jpg', '', '2024-06-08T02:00:00Z');
    const clip = photo('captured-movie', 'capture.mp4', '2024-06-07', '2026-03-01T12:00:00Z');
    const captured = Array.from({ length: 60 }, (_, index) =>
      photo(`capture-${index}`, `capture-${index}.jpg`, '2024-06-07', '2026-02-01T12:00:00Z'));
    await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
      route.fulfill(wire(ListVectorFilesResponseSchema, { files: [...captured, clip, fallback, after] })));
    await page.route('**/api/files/v1/**/content', (route) => route.fulfill({ status: 404 }));

    await page.goto('/files/?view=photos');
    const gallery = page.getByRole('region', { name: 'Photo gallery' });
    const laterDay = gallery.getByRole('checkbox', { name: 'Select day June 8, 2024', exact: true });
    const earlierDay = gallery.getByRole('checkbox', { name: 'Select day June 7, 2024', exact: true });
    await expect(laterDay).toBeVisible();
    await expect(earlierDay).toBeVisible();
    expect((await laterDay.boundingBox())!.y).toBeLessThan((await earlierDay.boundingBox())!.y);
    const firstPhoto = gallery.getByRole('button', { name: 'capture-0.jpg', exact: true });
    await firstPhoto.press('Space');
    await expect(earlierDay).toHaveJSProperty('indeterminate', true);
    await laterDay.check();
    await earlierDay.check();
    await expect(page.getByRole('button', { name: '63 selected', exact: true })).toBeVisible();
    await expect(page.locator('.drive-footer')).toContainText('63 media items (63 selected)');
    await expect(earlierDay).toBeChecked();
    await earlierDay.press('Space');
    await expect(page.getByRole('button', { name: '1 selected', exact: true })).toBeVisible();
    await earlierDay.press('Control+c');
    await expect(page.getByRole('button', { name: 'Paste', exact: true })).toBeVisible();

    await page.getByRole('button', { name: 'List view', exact: true }).click();
    await setPhotoFilter(page, 'Media type', 'videos');
    await expect(laterDay).toHaveCount(0);
    await earlierDay.check();
    await expect(gallery.getByRole('button', { name: 'capture.mp4', exact: true })).toHaveAttribute('aria-pressed', 'true');
  });

  test('updates an open gallery when indexing finds a capture date', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await page.clock.install();
    await mockWorkspace(page, baseURL);
    const entry = {
      ...file, entryId: 'pending-photo', name: 'pending.jpg',
      modifiedAt: create(TimestampSchema, { seconds: BigInt(Date.UTC(2026, 6, 12, 12) / 1000) })
    };
    let indexed = false;
    await page.route(indexingRpc, (route) => route.fulfill(wire(GetIndexingStatusResponseSchema, {
      totalItems: 1n, pendingItems: indexed ? 0n : 1n, completedItems: indexed ? 1n : 0n
    })));
    await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
      route.fulfill(wire(ListVectorFilesResponseSchema, {
        files: [{ entry, path: entry.name, captureDate: indexed ? '2024-06-07' : '' }]
      })));
    await page.route('**/api/files/v1/pending-photo/content', (route) => route.fulfill({ status: 404 }));

    await page.goto('/files/?view=photos');
    const fallbackDay = page.getByRole('checkbox', { name: 'Select day July 12, 2026', exact: true });
    await fallbackDay.check();
    await expect(page.getByRole('button', { name: 'Indexing status' })).toHaveAccessibleDescription('Indexing 0 of 1 items');
    indexed = true;
    await page.clock.runFor(2500);
    await expect(page.getByRole('checkbox', { name: 'Select day June 7, 2024', exact: true })).toBeChecked();
    await expect(fallbackDay).toHaveCount(0);
    await expect(page.getByRole('button', { name: '1 selected', exact: true })).toBeVisible();
  });
});

test('filters automatic face groups and keeps a corrected face out of its original group', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const first = { ...file, entryId: 'auto-first', name: 'first.jpg' };
  const second = { ...file, entryId: 'auto-second', name: 'second.jpg' };
  const third = { ...file, entryId: 'auto-third', name: 'third.jpg' };
  const face = (id: string, groupId: string) => ({
    faceId: id, groupId, left: 0.1, top: 0.2, right: 0.6, bottom: 0.8
  });
  const response = { files: [
    { entry: first, path: 'first.jpg', faces: [face('face-1', 'group-a')] },
    { entry: second, path: 'second.jpg', faces: [face('face-2', 'group-a')] },
    { entry: third, path: 'third.jpg', faces: [face('face-3', 'group-b')] }
  ] };
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
    route.fulfill(wire(ListVectorFilesResponseSchema, response)));
  await page.route('**/arcdos.search.v1.SearchService/GetPhotoFaces', (route) => {
    const request = fromBinary(GetPhotoFacesRequestSchema, route.request().postDataBuffer()!);
    return route.fulfill(wire(GetPhotoFacesResponseSchema, {
      scanComplete: true,
      faces: response.files.find(({ entry }) => entry.entryId === request.entryId)?.faces ?? []
    }));
  });
  await page.route('**/arcdos.search.v1.SearchService/UpdatePhotoFace', (route) => {
    const request = fromBinary(UpdatePhotoFaceRequestSchema, route.request().postDataBuffer()!);
    expect(request.entryId).toBe(first.entryId);
    expect(request.faceId).toBe('face-1');
    expect(request.expectedRevision).toBe(first.revision);
    return route.fulfill(wire(UpdatePhotoFaceResponseSchema, { face: request.change.case === 'groupName'
      ? { ...face('face-1', 'group-a'), groupName: request.change.value, manual: true }
      : { ...face('face-1', 'group-c'), manual: true } }));
  });
  await page.goto('/files/?view=photos');
  const gallery = page.getByRole('region', { name: 'Photo gallery' });
  const filter = page.getByRole('combobox', { name: 'Face group' });
  await setPhotoFilter(page, 'Face group', 'group-a');
  await expect(page.locator('.drive-footer').getByText('2 photos', { exact: true })).toBeVisible();
  await gallery.getByRole('button', { name: 'first.jpg', exact: true }).dblclick();
  const preview = page.getByRole('dialog', { name: 'first.jpg' });
  await preview.getByRole('tab', { name: 'Faces', exact: true }).click();
  await preview.getByRole('button', { name: 'Face 1, ungrouped', exact: true }).click();
  const correction = preview.getByRole('form', { name: 'Face corrections' });
  await correction.getByRole('textbox', { name: 'Group name' }).fill('Maya');
  await correction.getByRole('button', { name: 'Save face correction' }).click();
  await expect(correction.getByRole('textbox', { name: 'Group name' })).toHaveValue('Maya');
  await correction.getByRole('combobox', { name: 'Correction' }).selectOption('separate');
  await correction.getByRole('button', { name: 'Save face correction' }).click();
  await expect(correction.getByRole('textbox', { name: 'Group name' })).toHaveValue('');
  await preview.getByRole('button', { name: 'Close preview' }).click();
  await expect(page.locator('.drive-footer').getByText(/^1 photo/)).toBeVisible();
  await expect(gallery.getByRole('button', { name: 'second.jpg', exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Photo filters', exact: true }).click();
  await expect(filter.getByRole('option', { name: 'Maya (1)' })).toHaveCount(1);
});

test('copies a context selection and cuts a single item using Paste on the folder background', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const secondFile = { ...file, entryId: 'second-file', name: 'notes.md' };
  let movedFile = { ...file, entryId: 'move-file', parentId: root.entryId, name: 'move.txt' };
  const copies: typeof file[] = [];
  const copiedIds: string[] = [];
  await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) => {
    const request = fromBinary(ListEntriesRequestSchema, route.request().postDataBuffer()!);
    const parentId = request.parentId || root.entryId;
    const entries = parentId === folder.entryId ? [file, secondFile] : [folder, ...copies];
    if (movedFile.parentId === parentId) entries.push(movedFile);
    return route.fulfill(wire(ListEntriesResponseSchema, { entries, totalEntries: BigInt(entries.length) }));
  });
  await page.route('**/arcdos.files.v1.FileService/CopyEntry', (route) => {
    const request = fromBinary(CopyEntryRequestSchema, route.request().postDataBuffer()!);
    expect(request.destinationParentId).toBe(root.entryId);
    copiedIds.push(request.entryId);
    const entry = { ...file, entryId: `copy-${request.entryId}`, parentId: root.entryId, name: request.name };
    copies.push(entry);
    return route.fulfill(wire(CopyEntryResponseSchema, { entry }));
  });
  await page.route('**/arcdos.files.v1.FileService/MoveEntry', (route) => {
    const request = fromBinary(MoveEntryRequestSchema, route.request().postDataBuffer()!);
    expect(request).toMatchObject({ entryId: movedFile.entryId, destinationParentId: folder.entryId });
    movedFile = { ...movedFile, parentId: request.destinationParentId };
    return route.fulfill(wire(MoveEntryResponseSchema, { entry: movedFile }));
  });

  await page.setViewportSize({ width: 1280, height: 900 });
  await page.goto(folderUrl);
  const canvas = page.getByRole('region', { name: 'File entries' });
  const folderMenu = page.getByRole('menu', { name: 'Folder actions' });
  const paste = folderMenu.getByRole('menuitem', { name: 'Paste', exact: true });
  const openFolderMenu = () => canvas.click({ button: 'right', position: { x: 16, y: 300 } });
  const tile = (name: string) => canvas.getByRole('button', { name, exact: true });
  await openFolderMenu();
  await expect(folderMenu.getByRole('menuitem', { name: 'New folder', exact: true })).toBeEnabled();
  await expect(folderMenu.getByRole('menuitem', { name: 'Create file', exact: true })).toBeEnabled();
  await expect(paste).toBeDisabled();
  await page.keyboard.press('Escape');

  await tile(file.name).click();
  await tile(secondFile.name).click({ modifiers: ['ControlOrMeta'] });
  await tile(secondFile.name).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Copy', exact: true }).click();
  await expect(page.getByRole('button', { name: 'Paste', exact: true })).toBeEnabled();
  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: 'My files', exact: true }).click();
  await expect(tile(folder.name)).toBeVisible();
  await openFolderMenu();
  await paste.click();
  await expect(tile(file.name)).toBeVisible();
  await expect(tile(secondFile.name)).toBeVisible();
  expect(copiedIds.sort()).toEqual([file.entryId, secondFile.entryId].sort());

  await tile(folder.name).click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Cut', exact: true })).toBeEnabled();
  await expect(page.getByRole('menuitem', { name: 'Copy', exact: true })).toBeDisabled();
  await page.keyboard.press('Escape');
  await tile(file.name).click();
  await tile(movedFile.name).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Cut', exact: true }).click();
  await tile(folder.name).dblclick();
  await expect(page).toHaveURL(folderUrl);
  await openFolderMenu();
  await paste.click();
  await expect(tile(movedFile.name)).toBeVisible();
  await openFolderMenu();
  await expect(paste).toBeDisabled();
});

test('manages media with the shared file controls in Photos', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const clip = await readFile(new URL('./fixtures/graph-movie.webm', import.meta.url));
  let movie = { ...file, entryId: 'trip-video', name: 'clip.webm', sizeBytes: BigInt(clip.length) };
  const picture = { ...file, entryId: 'trip-photo', name: 'still.jpg' };
  let trashed = false;
  let copied = false;
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) => {
    const request = fromBinary(ListVectorFilesRequestSchema, route.request().postDataBuffer()!);
    expect(request).toMatchObject({ photosOnly: true, includeVideos: true });
    return route.fulfill(wire(ListVectorFilesResponseSchema, { files: [
      { entry: picture, path: `${folder.name}/${picture.name}` },
      ...(trashed ? [] : [{ entry: movie, path: `${folder.name}/${movie.name}` }])
    ] }));
  });
  await page.route('**/api/files/v1/trip-video/content', (route) => route.fulfill({ contentType: 'video/webm', body: clip }));
  await page.route('**/arcdos.files.v1.FileService/CopyEntry', (route) => {
    const request = fromBinary(CopyEntryRequestSchema, route.request().postDataBuffer()!);
    expect(request).toMatchObject({ entryId: movie.entryId, destinationParentId: root.entryId });
    copied = true;
    return route.fulfill(wire(CopyEntryResponseSchema, { entry: { ...movie, entryId: 'copied-video', parentId: root.entryId } }));
  });
  await page.route('**/arcdos.files.v1.FileService/MoveEntry', (route) => {
    const request = fromBinary(MoveEntryRequestSchema, route.request().postDataBuffer()!);
    expect(request).toMatchObject({ entryId: movie.entryId, expectedRevision: movie.revision, destinationParentId: folder.entryId });
    movie = { ...movie, name: request.name, revision: 'renamed-r2' };
    return route.fulfill(wire(MoveEntryResponseSchema, { entry: movie }));
  });
  await page.route('**/arcdos.files.v1.FileService/TrashEntry', (route) => {
    const request = fromBinary(TrashEntryRequestSchema, route.request().postDataBuffer()!);
    expect(request).toMatchObject({ entryId: movie.entryId, expectedRevision: movie.revision });
    trashed = true;
    return route.fulfill(wire(TrashEntryResponseSchema, { entry: { ...movie, trashed: true } }));
  });

  await page.goto('/files/?view=photos');
  const gallery = page.getByRole('region', { name: 'Photo gallery' });
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  await setPhotoFilter(page, 'Media type', 'videos');
  await expect(gallery.getByRole('button', { name: picture.name, exact: true })).toHaveCount(0);
  const video = gallery.getByRole('button', { name: 'clip.webm', exact: true });
  await expect(video.locator('img')).toHaveJSProperty('naturalWidth', 32);
  await page.getByRole('button', { name: 'List view', exact: true }).click();
  await expect(page.getByRole('button', { name: 'List view', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await video.dblclick();
  const viewer = page.getByRole('dialog', { name: 'clip.webm' });
  await expect(viewer.locator('video')).toBeVisible();
  await expect(viewer.getByRole('complementary', { name: 'Details' })).toBeVisible();
  await viewer.getByRole('button', { name: 'Close preview' }).click();
  await expect(video).toHaveAttribute('aria-pressed', 'true');
  await expect(gallery.getByRole('button', { name: 'Favorite clip.webm' })).toHaveCount(0);
  const menu = page.getByRole('menu', { name: 'Actions for clip.webm' });
  await video.click({ button: 'right' });
  await menu.getByRole('menuitem', { name: 'Add to favorites' }).click();
  await video.click({ button: 'right' });
  await expect(menu.getByRole('menuitem', { name: 'Remove from favorites' })).toBeVisible();
  await page.keyboard.press('Escape');

  await video.press('Control+c');
  await page.getByRole('button', { name: 'Paste', exact: true }).click();
  await expect(page.getByText('Items copied.', { exact: true })).toBeVisible();
  expect(copied).toBe(true);
  await video.click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Rename', exact: true }).click();
  const rename = page.getByRole('dialog', { name: 'Rename item' });
  await rename.getByRole('textbox', { name: 'Name', exact: true }).fill('renamed.webm');
  await rename.getByRole('button', { name: 'Save name', exact: true }).click();
  const renamed = gallery.getByRole('button', { name: 'renamed.webm', exact: true });
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  await renamed.press('Space');
  await renamed.press('Delete');
  const trash = page.getByRole('dialog', { name: 'Move to trash' });
  await trash.getByRole('button', { name: 'Move to trash' }).click();
  await expect(renamed).toHaveCount(0);
  expect(trashed).toBe(true);
});

test.describe('workspace file map', () => {
  test('corrects topics individually and in a batch, and restores suggestions', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await mockWorkspace(page, baseURL);
    const files: MessageInitShape<typeof ListVectorFilesResponseSchema>['files'] = [
      { entry: { ...file, entryId: 'image-1', revision: 'img-r1', name: 'first.jpg' }, path: 'first.jpg',
        imageTopic: 'bicycle', suggestedImageTopic: 'bicycle', supportsImageTopic: true,
        position: { space: VectorSpace.IMAGE, modelId: 'image', x: 1 } },
      { entry: { ...file, entryId: 'image-2', revision: 'img-r2', name: 'second.png' }, path: 'second.png',
        supportsImageTopic: true }
    ];
    await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
      route.fulfill(wire(ListVectorFilesResponseSchema, { files })));
    await page.route('**/arcdos.search.v1.SearchService/GetImageNeighbors', (route) =>
      route.fulfill(wire(GetImageNeighborsResponseSchema)));
    const actions: { ids: string[]; topic?: string }[] = [];
    await page.route('**/arcdos.search.v1.SearchService/SetImageTopics', (route) => {
      const { topic, targets } = fromBinary(SetImageTopicsRequestSchema, route.request().postDataBuffer()!);
      expect(targets.map((target) => target.expectedRevision)).toEqual(targets.map((target) =>
        target.entryId === 'image-1' ? 'img-r1' : 'img-r2'));
      actions.push({ ids: targets.map((target) => target.entryId), topic });
      return route.fulfill(wire(SetImageTopicsResponseSchema, { topic: topic?.toLowerCase() }));
    });
    await page.goto('/files/');
    await openSearch(page);
    await page.getByRole('dialog', { name: 'Search workspace' }).getByRole('button', { name: 'Map', exact: true }).click();
    const map = page.getByRole('dialog', { name: 'Search workspace' });
    await map.getByRole('button', { name: 'Split', exact: true }).click();
    await map.getByRole('combobox', { name: 'View', exact: true }).selectOption('topics');
    const mapFiles = map.getByRole('list', { name: 'Search matches' });
    const selection = map.getByRole('region', { name: 'Selected file' });
    const editor = map.getByRole('form', { name: 'Edit image topics' });
    await mapFiles.locator('.hit-open').filter({ hasText: /first.jpg/ }).click();
    await expect(selection.getByText('Image topic · bicycle · Suggested')).toBeVisible();
    await selection.getByRole('button', { name: 'Edit topic' }).click();
    await editor.getByRole('textbox', { name: 'Topic' }).fill('Cycling');
    await editor.getByRole('button', { name: 'Save topic' }).click();
    await expect(selection.getByText('Image topic · cycling · Manual')).toBeVisible();

    await map.getByRole('button', { name: 'Select images' }).click();
    await mapFiles.getByRole('checkbox', { name: 'Select first.jpg' }).check();
    await mapFiles.getByRole('checkbox', { name: 'Select second.png' }).check();
    await map.getByRole('button', { name: 'Edit topics (2)' }).click();
    await editor.getByRole('combobox', { name: 'Topic action' }).selectOption('clear');
    await editor.getByRole('button', { name: 'Save topic' }).click();
    await expect(map.getByText('Updated topics for 2 images.', { exact: true })).toBeVisible();
    await expect(selection.getByText('Unclassified · Manual')).toBeVisible();
    await selection.getByRole('button', { name: 'Edit topic' }).click();
    await editor.getByRole('combobox', { name: 'Topic action' }).selectOption('automatic');
    await editor.getByRole('button', { name: 'Save topic' }).click();
    await expect(selection.getByText('Image topic · bicycle · Suggested')).toBeVisible();
    expect(actions).toEqual([
      { ids: ['image-1'], topic: 'Cycling' },
      { ids: ['image-1', 'image-2'], topic: '' },
      { ids: ['image-1'], topic: undefined }
    ]);
  });

  test('connects photos by primary topic and uses server matches in Embeddings', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await mockWorkspace(page, baseURL);
    const image = (name: string, revision: string, x: number, imageTopic: string) => ({
      entry: { ...file, entryId: name, name, revision },
      path: name,
      imageTopic,
      position: { space: VectorSpace.IMAGE, modelId: 'image', x, y: 0, z: 0 }
    });
    const yellow = image('fixture-08.jpg', 'yellow-r1', 0, 'bicycle');
    const blue = image('fixture-09.jpg', 'blue-r1', 1, 'bicycle');
    const kayak = image('fixture-10.jpg', 'kayak-r1', 0.01, 'kayak');
    const other = image('fixture-11.jpg', 'other-r1', 2, '');
    await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
      route.fulfill(wire(ListVectorFilesResponseSchema, { files: [yellow, blue, kayak, other] })));
    const requests: string[] = [];
    await page.route('**/arcdos.search.v1.SearchService/GetImageNeighbors', (route) => {
      const { entryId, revision } = fromBinary(GetImageNeighborsRequestSchema, route.request().postDataBuffer()!);
      requests.push(entryId);
      if (entryId === yellow.entry.entryId) expect(revision).toBe(yellow.entry.revision);
      return route.fulfill(wire(GetImageNeighborsResponseSchema, { neighbors: entryId === yellow.entry.entryId
        ? [{ entryId: blue.entry.entryId, revision: blue.entry.revision, similarity: 0.8 }] : [] }));
    });
    await page.goto('/files/');
    await openSearch(page);
    await page.route(searchRpc, route => route.fulfill(wire(SearchFilesResponseSchema, { hits: [kayak] })));
    const map = page.getByRole('dialog', { name: 'Search workspace' });
    const view = map.getByRole('combobox', { name: 'View', exact: true });
    const mapFiles = map.getByRole('list', { name: 'Search matches' });
    const selection = map.getByRole('region', { name: 'Selected file' });
    await view.selectOption('topics');
    await expect(map.getByText('4 files')).toBeVisible();
    await mapFiles.locator('.hit-open').filter({ hasText: /fixture-08/ }).click();
    await expect(selection.getByText('Linked by bicycle')).toBeVisible();
    const filter = map.getByRole('searchbox', { name: 'Search files' });
    await filter.fill('kayak');
    await expect(mapFiles.getByRole('listitem')).toHaveCount(1);
    await mapFiles.locator('.hit-open').filter({ hasText: /fixture-10/ }).click();
    await expect(selection.getByText('Image topic · kayak')).toBeVisible();
    await expect(selection.getByText('Linked by', { exact: false })).toHaveCount(0);
    await filter.clear();
    await mapFiles.locator('.hit-open').filter({ hasText: /fixture-11/ }).click();
    await expect(selection.getByText('Unclassified')).toBeVisible();
    expect(requests).toEqual([]);
    await view.selectOption('embeddings');
    await mapFiles.locator('.hit-open').filter({ hasText: /fixture-08/ }).click();
    const matches = selection.getByRole('list', { name: 'Visual matches' });
    await expect(matches.getByRole('button')).toHaveCount(1);
    await expect(matches.getByRole('button', { name: 'fixture-09.jpg' })).toBeVisible();
    expect(requests).toContain(yellow.entry.entryId);
  });

  test('loads all pages, renders an orbitable graph, colors files, and opens a selection', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    // The strand highlight check measures bright pixels against the dark canvas.
    await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'dark' });
    await mockWorkspace(page, baseURL);
    const text = { entry: file, path: `${folder.name}/${file.name}`, tags: ['review', '2026'],
      position: { space: VectorSpace.TEXT, modelId: 'text', x: -0.5, y: 0.6, z: 0.3 } };
    const related = { entry: { ...file, entryId: 'budget', name: 'budget.csv' }, path: 'budget.csv', tags: ['finance'],
      position: { space: VectorSpace.TEXT, modelId: 'text', x: 0.8, y: -0.4, z: 0.2 } };
    const image = { entry: { ...file, entryId: 'image', name: 'sailboat.webp' }, path: 'sailboat.webp',
      position: { space: VectorSpace.IMAGE, modelId: 'image', x: 1, y: 0.4, z: 0.6 } };
    const archive = { entry: { ...file, entryId: 'archive', name: 'packed.zip' }, path: 'packed.zip', tags: ['archive'] };
    const pageTokens: string[] = [];
    await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) => {
      const { pageToken } = fromBinary(ListVectorFilesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
      pageTokens.push(pageToken);
      return route.fulfill(wire(ListVectorFilesResponseSchema, !pageToken ? { files: [text], nextPageToken: 'cursor-1' }
        : pageToken === 'cursor-1' ? { nextPageToken: 'cursor-2' } : { files: [related, image, archive] }));
    });

    await page.goto('/files/');
    const search = await openSearch(page);
    await search.getByRole('button', { name: 'Map', exact: true }).click();
    const map = page.getByRole('dialog', { name: 'Search workspace' });
    await expect(search).toBeVisible();
    await expect(map.getByText('4 files')).toBeVisible();
    expect(pageTokens).toEqual(['', 'cursor-1', 'cursor-2']);
    const canvas = map.getByLabel('Interactive three-dimensional file embedding graph');
    const controls = map.getByRole('group', { name: 'Map controls' });
    for (const name of ['Connections', 'Thumbnails', 'Reset view', 'Auto-rotate']) {
      const control = controls.getByRole('button', { name, exact: true });
      await expect(control).toHaveText('');
      await expect(control).toHaveAttribute('title', new RegExp(`^${name}`));
    }
    const reset = controls.getByRole('button', { name: 'Reset view' });
    await expect(reset).toBeEnabled();
    await expect(canvas).toHaveCSS('opacity', '1');
    const legend = map.getByRole('list', { name: 'Color legend' });
    const legendToggle = map.getByRole('button', { name: /^(Hide|Show) legend$/ });
    await map.getByLabel('Color by').selectOption('extension');
    await expect(legend).toBeVisible();
    await expect(legend.locator('small')).toHaveCount(0);
    const dotSnapshot = async () => createHash('sha256').update(
      await canvas.screenshot({ style: '.legend { opacity: 0 !important; }' })
    ).digest('hex');
    const allGroups = await dotSnapshot();
    await legend.getByText('.txt', { exact: true }).hover();
    await expect.poll(dotSnapshot).not.toBe(allGroups);
    await legendToggle.hover();
    await expect.poll(dotSnapshot).toBe(allGroups);
    await legendToggle.click();
    await expect(legendToggle).toHaveAttribute('aria-expanded', 'false');
    await expect(legend).toBeHidden();
    const snapshot = async () => createHash('sha256').update(await canvas.screenshot({ style: '.map-controls { opacity: 0 !important; }' })).digest('hex');
    const paint = () => page.evaluate(() => new Promise<void>((resolve) => {
      requestAnimationFrame(() => requestAnimationFrame(() => resolve()));
    }));
    const rotate = map.getByRole('button', { name: 'Auto-rotate' });
    await expect(rotate).toHaveAttribute('aria-pressed', 'true');
    await rotate.click();
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await paint();
    const before = await snapshot();
    const connections = map.getByRole('button', { name: 'Connections' });
    await expect(connections).toHaveAttribute('aria-pressed', 'true');
    await connections.click();
    await expect(connections).toHaveAttribute('aria-pressed', 'false');
    await expect.poll(snapshot).not.toBe(before);
    await connections.click();
    await expect.poll(snapshot).toBe(before);
    const bounds = (await canvas.boundingBox())!;
    await page.mouse.move(bounds.x + bounds.width * 0.4, bounds.y + bounds.height * 0.4);
    await page.mouse.down();
    await page.mouse.move(bounds.x + bounds.width * 0.6, bounds.y + bounds.height * 0.6, { steps: 12 });
    await page.mouse.up();
    expect(await snapshot()).not.toBe(before);
    await reset.click();
    await expect.poll(snapshot).toBe(before);
    await canvas.focus();
    const resetView = await snapshot();
    await canvas.press('ArrowLeft');
    await expect.poll(snapshot).not.toBe(resetView);
    await reset.click();
    await expect.poll(snapshot).toBe(before);

    const reflectedRange = async () => page.evaluate(async (png) => {
      const bytes = Uint8Array.from(atob(png), (character) => character.charCodeAt(0));
      const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
      const crop = new OffscreenCanvas(bitmap.width, Math.floor(bitmap.height * 0.8));
      const context = crop.getContext('2d')!;
      context.drawImage(bitmap, 0, 0);
      bitmap.close();
      const pixels = context.getImageData(0, 0, crop.width, crop.height).data;
      let left = crop.width;
      let right = 0;
      for (let index = 64 * crop.width * 4; index < pixels.length; index += 4) {
        const [red, green, blue] = [pixels[index], pixels[index + 1], pixels[index + 2]];
        const dimmest = Math.min(red, green, blue);
        if (dimmest > 175 && Math.max(red, green, blue) - dimmest < 35) {
          const x = (index / 4) % crop.width;
          left = Math.min(left, x);
          right = Math.max(right, x);
        }
      }
      return right < left ? null : { left, right };
    }, (await canvas.screenshot()).toString('base64'));

    expect(await reflectedRange()).toBeNull();
    await expect(rotate).toHaveAttribute('aria-pressed', 'false');
    await rotate.click();
    await expect(rotate).toHaveAttribute('aria-pressed', 'true');
    const sweep: { center: number; width: number; time: number }[] = [];
    await expect.poll(async () => {
      const reflection = await reflectedRange();
      if (reflection) {
        const { left, right } = reflection;
        sweep.push({ center: (left + right) / 2, width: right - left, time: performance.now() });
        return false;
      }
      return sweep.some((frame) => frame.width > 45);
    }, { intervals: [20] }).toBe(true);
    expect(Math.abs(sweep.at(-1)!.center - sweep[0].center)).toBeGreaterThan(20);
    expect(sweep.at(-1)!.time - sweep[0].time).toBeLessThan(1000);
    await page.mouse.move(bounds.x + bounds.width / 2, bounds.y + 64);
    await paint();
    const paused = await snapshot();
    await paint();
    expect(await snapshot()).toBe(paused);
    await rotate.click();
    await expect(rotate).toHaveAttribute('aria-pressed', 'false');
    await reset.click();
    await expect.poll(snapshot).toBe(before);

    await map.getByRole('button', { name: 'Split', exact: true }).click();
    {
      const row = map.getByRole('list', { name: 'Search matches' }).locator('.hit-open').filter({ hasText: 'report.txt' });
      await row.hover();
      await expect(map.locator('.marker')).toBeVisible();
      await expect(map.locator('.marker')).toHaveText(file.name);
      await legendToggle.hover();
      await expect(map.locator('.marker')).toBeHidden();
    }
    const sidebar = map.locator('.map-pane');
    const splitter = map.getByRole('separator', { name: 'Resize map sidebar' });
    const initialSidebar = (await sidebar.boundingBox())!.width;
    const handle = (await splitter.boundingBox())!;
    await page.mouse.move(handle.x + handle.width / 2, handle.y + 25);
    await page.mouse.down();
    await page.mouse.move(handle.x + handle.width / 2 + 48, handle.y + 25, { steps: 4 });
    await page.mouse.up();
    await expect(splitter).toHaveAttribute('aria-valuenow', String(initialSidebar + 48));
    await splitter.press('ArrowLeft');
    await expect(splitter).toHaveAttribute('aria-valuenow', String(initialSidebar + 32));
    await expect.poll(async () => (await sidebar.boundingBox())!.width).toBe(initialSidebar + 32);

    await legendToggle.press('Enter');
    await expect(legendToggle).toHaveAttribute('aria-expanded', 'true');
    await expect(legend.getByText('.txt', { exact: true })).toBeVisible();
    const legendRows = await legend.getByRole('listitem').evaluateAll((rows) => rows.map((row) => row.getBoundingClientRect().top));
    expect(legendRows).toHaveLength(4);
    expect(new Set(legendRows).size).toBe(4);
    await expect(map.getByText('Drag to orbit', { exact: false })).toHaveCount(0);
    await map.getByLabel('Color by').selectOption({ label: 'File type' });
    await expect(legend.getByText('Documents', { exact: true })).toBeVisible();
    await expect(legend.getByText('Data', { exact: true })).toBeVisible();
    await expect(legend.getByText('Archives', { exact: true })).toBeVisible();
    await expect(legend.getByText('Images', { exact: true })).toBeVisible();
    await map.getByLabel('Color by').selectOption({ label: 'Tag' });
    await expect(legend.getByText('review', { exact: true })).toBeVisible();
    await expect(legend.getByText('Untagged', { exact: true })).toBeVisible();
    async function setSpace(label: string) {
      await map.getByRole('button', { name: 'Search filters' }).click();
      await map.getByLabel('Embedding space').selectOption({ label });
      await page.keyboard.press('Escape');
    }
    await setSpace('No embedding');
    const list = map.getByRole('list', { name: 'Search matches' });
    await expect(list.getByRole('listitem')).toHaveCount(1);
    await expect(list.locator('.hit-open').filter({ hasText: 'packed.zip' })).toBeVisible();
    await setSpace('Image embeddings');
    await page.emulateMedia({ reducedMotion: 'reduce' });
    await reset.click();
    const resized = (await canvas.boundingBox())!;
    const centerX = resized.x + resized.width / 2;
    const centerY = resized.y + resized.height / 2;
    await page.emulateMedia({ reducedMotion: 'no-preference' });
    await paint();
    const resting = await snapshot();
    await page.mouse.move(centerX - 28, centerY, { steps: 8 });
    await paint();
    expect(await snapshot()).toBe(resting);
    await page.mouse.click(centerX, centerY);
    await expect(map.getByRole('region', { name: 'Selected file' }).getByRole('heading', { name: image.entry.name })).toBeVisible();
    await setSpace('Text embeddings');
    const unfocused = await snapshot();
    await list.locator('.hit-open').filter({ hasText: 'report.txt' }).click();
    await expect(map.getByRole('region', { name: 'Selected file' }).getByText('report.txt', { exact: true })).toBeVisible();
    await expect.poll(snapshot).not.toBe(unfocused);
    await map.getByRole('button', { name: 'Focus point' }).click();
    await map.getByRole('button', { name: 'Open file' }).click();
    await expect(page).toHaveURL(fileUrl);
    await expect(page.getByRole('dialog', { name: file.name })).toBeVisible();
    await page.keyboard.press('Escape');

    await page.setViewportSize({ width: 390, height: 844 });
    await openSearch(page);
    await page.getByRole('dialog', { name: 'Search workspace' }).getByRole('button', { name: 'Map', exact: true }).click();
    await expect(map).toBeInViewport();
    await expect(canvas).toBeInViewport();
    await expect(splitter).toBeHidden();
    await page.route(searchRpc, route => route.fulfill(wire(SearchFilesResponseSchema, { hits: [related] })));
    await map.getByRole('searchbox', { name: 'Search files' }).fill('finance');
    await map.getByRole('button', { name: 'Split', exact: true }).click();
    await expect(list.getByRole('listitem')).toHaveCount(1);
    await expect(list.locator('.hit-open')).toContainText('budget.csv');
  });
});

test('builds large File map connections in a worker and keeps the full legend scrollable', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await mockWorkspace(page, baseURL);
  await page.addInitScript(() => {
    const drawArrays = WebGL2RenderingContext.prototype.drawArrays;
    WebGL2RenderingContext.prototype.drawArrays = function (mode, first, count) {
      if (mode === this.LINES && count > 0 && this.canvas instanceof HTMLCanvasElement) {
        this.canvas.dataset.connectionVertices = String(count);
      }
      drawArrays.call(this, mode, first, count);
    };
  });
  const files = Array.from({ length: 1200 }, (_, index) => {
    const pair = Math.floor(index / 2);
    const group = `pair-${String(pair).padStart(3, '0')}`;
    const name = `fixture-${String(index).padStart(4, '0')}.txt`;
    return { entry: { ...file, entryId: name, name }, path: `${group}/${name}`, tags: [`tag-${name}`],
      position: { space: VectorSpace.TEXT, modelId: 'text', x: pair * 4 + index % 2 } };
  });
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files })));
  await page.goto('/files/');
  const worker = page.waitForEvent('worker', (worker) => worker.url().includes('vector-connections'));
  const search = await openSearch(page);
  await search.getByRole('button', { name: 'Map', exact: true }).click();
  const map = page.getByRole('dialog', { name: 'Search workspace' });
  const canvas = map.getByLabel('Interactive three-dimensional file embedding graph');
  await worker;
  await expect(map.getByRole('button', { name: 'Connections' })).toHaveAttribute('aria-busy', 'false');
  await expect(canvas).toHaveAttribute('data-connection-vertices', '1200');

  await map.getByLabel('Color by').selectOption({ label: 'Tag' });
  const legend = map.getByRole('list', { name: 'Color legend' });
  const rows = legend.getByRole('listitem');
  await expect(rows.first()).toHaveAttribute('aria-setsize', '1200');
  expect(await rows.count()).toBeLessThan(30);
  await legend.evaluate((list) => { list.scrollTop = list.scrollHeight; });
  await expect(legend.getByText('tag-fixture-1199.txt', { exact: true })).toBeVisible();
  expect(await rows.count()).toBeLessThan(30);

  await page.route(searchRpc, route => route.fulfill(wire(SearchFilesResponseSchema, { hits: files.slice(2, 4) })));
  await map.getByRole('searchbox', { name: 'Search files' }).fill('pair-001/');
  await expect(canvas).toHaveAttribute('data-connection-vertices', '2');
  await expect(rows).toHaveCount(2);
});

test('shows picture and movie thumbnails in the file grid and File map', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await mockWorkspace(page, baseURL);
  await page.addInitScript(() => {
    const drawElements = WebGL2RenderingContext.prototype.drawElements;
    WebGL2RenderingContext.prototype.drawElements = function (mode, count, type, offset) {
      if (mode === this.POINTS && this.canvas instanceof HTMLCanvasElement) this.canvas.dataset.drawnDots = String(count);
      drawElements.call(this, mode, count, type, offset);
    };
  });
  // Solid-color synthetic samples make thumbnail pixels easy to distinguish from colored dots.
  const [photo, clip] = await Promise.all(['graph-photo.png', 'graph-movie.webm'].map((name) =>
    readFile(new URL(`./fixtures/${name}`, import.meta.url))));
  // The size hint exercises the grid path for photos larger than its previous 1 MiB limit.
  const picture = { entry: { ...file, parentId: root.entryId, entryId: 'graph-photo', name: 'graph-photo.png', sizeBytes: 2n * 1024n * 1024n },
    path: 'graph-photo.png', position: { space: VectorSpace.IMAGE, modelId: 'media', x: -1 } };
  const movie = { entry: { ...file, parentId: root.entryId, entryId: 'graph-movie', name: 'graph-movie.webm', sizeBytes: BigInt(clip.length) },
    path: 'graph-movie.webm', position: { space: VectorSpace.IMAGE, modelId: 'media', x: 1 } };
  // Use the short clip to exercise both the bounded preview and the range-stream path.
  const streamedMovie = { ...movie, entry: { ...movie.entry, sizeBytes: 32n * 1024n * 1024n } };
  const textFile = { entry: file, path: file.name, position: { space: VectorSpace.IMAGE, modelId: 'media', x: 0 } };
  await page.route('**/api/files/v1/graph-photo/content', (route) => route.fulfill({ contentType: 'image/png', body: photo }));
  await page.route('**/api/files/v1/graph-movie/content', (route) => {
    const range = route.request().headers().range;
    return route.fulfill({ contentType: 'video/webm', body: clip, status: range ? 206 : 200,
      headers: { 'Accept-Ranges': 'bytes', ...(range ? { 'Content-Range': `bytes 0-${clip.length - 1}/${clip.length}` } : {}) } });
  });
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files: [picture, streamedMovie, textFile] })));
  await page.route(searchRpc, (route) => route.fulfill(wire(SearchFilesResponseSchema, { hits: [picture, movie] })));
  await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) =>
    route.fulfill(wire(ListEntriesResponseSchema, {
      entries: [folder, picture.entry, streamedMovie.entry, { ...file, parentId: root.entryId }]
    })));

  const mediaPixels = async (canvas: Locator) => page.evaluate(async (png) => {
    const bytes = Uint8Array.from(atob(png), (character) => character.charCodeAt(0));
    const bitmap = await createImageBitmap(new Blob([bytes], { type: 'image/png' }));
    const crop = new OffscreenCanvas(bitmap.width, Math.floor(bitmap.height * 0.8));
    const context = crop.getContext('2d')!;
    context.drawImage(bitmap, 0, 0);
    bitmap.close();
    const pixels = context.getImageData(0, 0, crop.width, crop.height).data;
    let green = 0;
    let red = 0;
    for (let index = 0; index < pixels.length; index += 4) {
      const [r, g, b] = [pixels[index], pixels[index + 1], pixels[index + 2]];
      if (g > 175 && r < 100 && b < 100) green++;
      if (r > 175 && g < 100 && b < 100) red++;
    }
    return Math.min(green, red);
  }, (await canvas.screenshot()).toString('base64'));

  await page.goto('/files/');
  await page.getByRole('button', { name: 'Grid view', exact: true }).click();
  const grid = page.getByRole('list', { name: 'Files and folders' });
  const entries = grid.getByRole('listitem');
  await expect(entries).toHaveCount(4);
  for (const { entry } of [picture, movie]) {
    const thumbnail = grid.getByRole('button', { name: entry.name, exact: true }).locator('img');
    await expect(thumbnail).toHaveJSProperty('naturalWidth', 32, { timeout: 10_000 });
    await expect(thumbnail).toHaveCSS('object-fit', 'cover');
  }
  const cards = [];
  for (const item of await entries.all()) {
    const card = await item.boundingBox();
    const label = await item.locator('.entry-title').boundingBox();
    if (!card || !label) throw new Error('Expected a visible card and filename.');
    const thumbnail = item.locator('img');
    if (await thumbnail.count()) {
      const image = await thumbnail.boundingBox();
      expect(image).toEqual({ x: card.x + 1, y: card.y + 1, width: card.width - 2, height: card.height - 2 });
      expect(label.y).toBeGreaterThan(card.y + card.height / 2);
      expect(label.y + label.height).toBeLessThan(card.y + card.height - 1);
    }
    cards.push({ ...card, labelBottom: label.y + label.height });
  }
  cards.sort((left, right) => left.x - right.x);
  for (let index = 1; index < cards.length; index++) {
    const previous = cards[index - 1];
    const current = cards[index];
    expect(current.labelBottom).toBe(previous.labelBottom);
    expect(current.x - previous.x - previous.width).toBeCloseTo(8, 1);
  }
  const search = await openSearch(page);
  await search.getByRole('button', { name: 'Map', exact: true }).click();
  const map = page.getByRole('dialog', { name: 'Search workspace' });
  const mapCanvas = map.getByLabel('Interactive three-dimensional file embedding graph');
  await expect(map.getByRole('button', { name: 'Map', exact: true })).toHaveAttribute('aria-pressed', 'true');
  const mapViewport = map.locator('.map-viewport');
  await expect(map.getByRole('button', { name: 'Light canvas', exact: true })).toHaveCount(0);
  await page.emulateMedia({ colorScheme: 'dark' });
  await expect(mapViewport).not.toHaveClass(/light-canvas/);
  await page.evaluate(() => { globalThis.document.documentElement.dataset.theme = 'light'; });
  await expect(mapViewport).toHaveClass(/light-canvas/);
  await expect(map.getByRole('list', { name: 'Color legend' })).toHaveCSS('color', 'rgb(27, 42, 65)');
  await page.emulateMedia({ colorScheme: 'light' });
  await page.evaluate(() => { globalThis.document.documentElement.dataset.theme = 'dark'; });
  await expect(mapViewport).not.toHaveClass(/light-canvas/);
  await page.evaluate(() => { delete globalThis.document.documentElement.dataset.theme; });
  await expect(mapViewport).toHaveClass(/light-canvas/);
  await page.emulateMedia({ colorScheme: 'dark' });
  await expect(mapViewport).not.toHaveClass(/light-canvas/);
  const thumbnails = map.getByRole('button', { name: 'Thumbnails', exact: true });
  await expect(thumbnails).toHaveAttribute('aria-pressed', 'true');
  await expect.poll(() => mediaPixels(mapCanvas), { timeout: 10_000 }).toBeGreaterThan(400);
  await expect(mapCanvas).toHaveAttribute('data-drawn-dots', '1');
  await thumbnails.click();
  await expect(thumbnails).toHaveAttribute('aria-pressed', 'false');
  await expect(mapCanvas).toHaveAttribute('data-drawn-dots', '3');
  await expect.poll(() => mediaPixels(mapCanvas)).toBeLessThan(400);
  await thumbnails.click();
  await expect(mapCanvas).toHaveAttribute('data-drawn-dots', '1');
  await expect.poll(() => mediaPixels(mapCanvas)).toBeGreaterThan(400);
  await map.getByRole('button', { name: 'Close search' }).click();

  await openSearch(page);
  await expect(search.getByRole('button', { name: 'Map', exact: true })).toHaveAttribute('aria-pressed', 'true');
  await search.getByRole('button', { name: 'Split', exact: true }).click();
  const initialSize = await search.boundingBox();
  await search.getByRole('searchbox').fill('graph');
  await expect(search.getByRole('list', { name: 'Search matches' }).getByRole('listitem')).toHaveCount(2);
  const graph = search.getByLabel('Interactive three-dimensional file embedding graph');
  await expect(graph).toBeVisible();
  const bounds = (await graph.boundingBox())!;
  expect(await search.boundingBox()).toEqual(initialSize);
  expect(bounds.width / initialSize!.width).toBeCloseTo(0.4, 1);
  await expect(search.getByRole('list', { name: 'Color legend' })).toHaveText(/Images.*Video/);
  const row = search.locator('[data-entry-id="graph-photo"]');
  await row.hover();
  await expect(search.locator('.marker')).toBeVisible();
  await expect(search.locator('.marker')).toHaveText('graph-photo.png');
  await search.getByRole('searchbox').hover();
  expect(bounds.height).toBeGreaterThan(page.viewportSize()!.height / 2);
  await expect.poll(() => mediaPixels(graph)).toBeGreaterThan(400);
  const searchLegend = search.getByRole('list', { name: 'Color legend' });
  await searchLegend.getByText('Images').hover();
  await expect.poll(() => mediaPixels(graph)).toBeLessThan(400);
  await search.getByRole('searchbox').hover();
  await expect.poll(() => mediaPixels(graph)).toBeGreaterThan(400);
  const viewport = search.locator('.map-viewport');
  await expect(viewport).not.toHaveClass(/light-canvas/);
  await page.emulateMedia({ colorScheme: 'light' });
  await expect(viewport).toHaveClass(/light-canvas/);
  await page.evaluate(() => { document.documentElement.dataset.theme = 'dark'; });
  await expect(viewport).not.toHaveClass(/light-canvas/);
});

test('keeps search matches scrollable and opens results on mobile', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const hits = Array.from({ length: 30 }, (_, index) => {
    const name = `fixture-${index}.txt`;
    return { entry: { ...file, entryId: `file-${index}`, name }, path: `${folder.name}/${name}` };
  });
  const report = { entry: file, path: `${folder.name}/${file.name}`,
    position: { space: VectorSpace.TEXT, modelId: 'text', x: -0.5, y: 0.6, z: 0.3 } };
  await page.route(searchRpc, (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer()!);
    return route.fulfill(wire(SearchFilesResponseSchema, { hits: request.query === 'report' ? [report] : [report, ...hits] }));
  });

  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/files/');
  const dialog = await openSearch(page);
  const query = dialog.getByRole('searchbox');
  await query.fill('files');
  const matches = dialog.getByRole('list', { name: 'Search matches' });
  await expect(matches.getByRole('listitem')).toHaveCount(31);
  const graph = dialog.getByRole('figure', { name: 'Embedding graph' });
  await expect(graph).toBeVisible();
  expect((await graph.boundingBox())!.y).toBeGreaterThan((await matches.boundingBox())!.y);
  await expect(dialog.getByRole('heading', { name: 'Search results' })).toHaveCount(0);
  await expect(dialog.locator('footer').getByRole('status')).toHaveText('31 matches');
  await matches.hover();
  await page.mouse.wheel(0, 360);
  await expect.poll(() => matches.evaluate((list) => list.scrollTop)).toBeGreaterThan(0);
  const typeFilters = dialog.getByRole('group', { name: 'File type' });
  await expect(typeFilters).toBeHidden();
  await dialog.getByRole('button', { name: 'Search filters', exact: true }).click();
  await expect(typeFilters).toBeVisible();
  await page.keyboard.press('Escape');
  await expect(typeFilters).toBeHidden();
  await query.fill('report');
  await expect(matches.getByRole('listitem')).toHaveCount(1);
  await matches.getByRole('button', { name: file.name, exact: true }).dblclick();
  await expect(page).toHaveURL(fileUrl);
  await expect(page.getByRole('dialog', { name: file.name })).toBeVisible();
});

test.describe('mobile file preview', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

  test('selects files and folders by tap without opening them in mobile selection mode', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await mockWorkspace(page, baseURL);
    await page.addInitScript(() => localStorage.setItem('arcdos.open-with-one-click', 'true'));
    await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) =>
      route.fulfill(wire(ListEntriesResponseSchema, { entries: [folder, { ...file, parentId: root.entryId }] })));
    await page.goto('/files/');
    const select = page.getByRole('button', { name: 'Select', exact: true });
    const canvas = page.getByRole('region', { name: 'File entries' });
    const folderTile = canvas.getByRole('button', { name: folder.name, exact: true });
    const fileTile = canvas.getByRole('button', { name: file.name, exact: true });

    await select.tap();
    await expect(select).toHaveAttribute('aria-pressed', 'true');
    await folderTile.tap();
    await fileTile.tap();
    await expect(folderTile).toHaveAttribute('aria-pressed', 'true');
    await expect(fileTile).toHaveAttribute('aria-pressed', 'true');
    await expect(page.getByRole('dialog')).toHaveCount(0);
    await expect(page).toHaveURL(/\/files\/$/);
    await fileTile.tap();
    await expect(fileTile).toHaveAttribute('aria-pressed', 'false');
    await expect(folderTile).toHaveAttribute('aria-pressed', 'true');

    await select.tap();
    await expect(select).toHaveAttribute('aria-pressed', 'false');
    await folderTile.tap();
    await expect(page).toHaveURL(/Field%20notes/);
  });

  test('shows content on tap, toggles details, and swipes between files while arrows are hidden', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    await mockWorkspace(page, baseURL);
    await page.addInitScript(() => localStorage.setItem('arcdos.open-with-one-click', 'true'));
    const note = { ...file, name: 'report.md' };
    const photo = { ...file, entryId: 'swipe-photo', name: 'still.png' };
    await page.route('**/arcdos.files.v1.FileService/GetEntry', (route) => {
      const request = fromBinary(GetEntryRequestSchema, route.request().postDataBuffer()!);
      const entry = [note, photo].find((item) => item.entryId === request.entryId
        || request.path.join('/') === `${folder.name}/${item.name}`);
      return entry ? route.fulfill(wire(GetEntryResponseSchema, { entry })) : route.fallback();
    });
    const image = await readFile(new URL('./fixtures/graph-photo.png', import.meta.url));
    await page.route('**/api/files/v1/swipe-photo/content', (route) =>
      route.fulfill({ contentType: 'image/png', body: image }));
    await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) =>
      route.fulfill(wire(ListEntriesResponseSchema, { entries: [note, photo] })));

    await page.goto(folderUrl);
    await page.getByRole('button', { name: note.name, exact: true }).tap();
    const text = page.getByRole('dialog', { name: note.name, exact: true });
    await expect(text.getByLabel('File contents')).toBeInViewport();
    await expect(text.getByText('Modified', { exact: true })).toBeHidden();
    await text.getByRole('button', { name: 'Show details' }).tap();
    await expect(text.getByText('Modified', { exact: true })).toBeVisible();
    await text.getByRole('button', { name: 'Hide details' }).tap();
    const next = text.getByRole('button', { name: 'Next file' });
    await expect(next).toBeVisible();
    await expect(next).toBeHidden({ timeout: 1_500 });
    await page.touchscreen.tap(195, 420);
    await expect(next).toBeVisible();
    await expect(next).toBeHidden({ timeout: 1_500 });

    const session = await page.context().newCDPSession(page);
    async function swipe(from: number, to: number) {
      await session.send('Input.dispatchTouchEvent', { type: 'touchStart', touchPoints: [{ x: from, y: 420 }] });
      await session.send('Input.dispatchTouchEvent', { type: 'touchMove', touchPoints: [{ x: to, y: 420 }] });
      await session.send('Input.dispatchTouchEvent', { type: 'touchEnd', touchPoints: [] });
    }

    await swipe(290, 100);
    const picture = page.getByRole('dialog', { name: photo.name, exact: true });
    await expect(picture.getByRole('img', { name: photo.name })).toBeInViewport();
    await swipe(195, 295);
    await expect(text.getByLabel('File contents')).toHaveText('synthetic');
  });
});

test('applies the saved double-click preference to Photos and search results', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const photo = { ...file, entryId: 'opening-preference-photo', name: 'still.png' };
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', (route) =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files: [{ entry: photo, path: photo.name }] })));
  await page.route(searchRpc, (route) =>
    route.fulfill(wire(SearchFilesResponseSchema, { hits: [{ entry: file, path: `${folder.name}/${file.name}` }] })));
  await page.addInitScript(() => localStorage.setItem('arcdos.open-with-one-click', 'false'));

  await page.goto('/files/?view=photos');
  const tile = page.getByRole('region', { name: 'Photo gallery' }).getByRole('button', { name: photo.name, exact: true });
  const photoViewer = page.getByRole('dialog', { name: photo.name, exact: true });
  await tile.click();
  await expect(tile).toHaveAttribute('aria-pressed', 'true');
  await expect(photoViewer).toHaveCount(0);
  await tile.dblclick();
  await expect(photoViewer).toBeVisible();
  await photoViewer.getByRole('button', { name: 'Close preview', exact: true }).click();

  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: 'My files', exact: true }).click();
  const search = await openSearch(page);
  await search.getByRole('searchbox', { name: 'Search files', exact: true }).fill('report');
  const hit = search.getByRole('button', { name: file.name, exact: true });
  await hit.click();
  await expect(search).toBeVisible();
  const row = search.locator('[data-entry-id="fixture-file"]');
  await row.dblclick({ position: { x: (await row.boundingBox())!.width - 4, y: 4 } });
  await expect(page).toHaveURL(fileUrl);
  await expect(page.getByRole('dialog', { name: file.name, exact: true })).toBeVisible();
});

test('switches Info through the context menu and opens the file from Info', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const secondFile = { ...file, entryId: 'second-file', name: 'another.txt' };
  await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) =>
    route.fulfill(wire(ListEntriesResponseSchema, { entries: [file, secondFile] })));
  await page.goto(folderUrl);
  const firstTile = page.getByRole('button', { name: file.name, exact: true });
  const secondTile = page.getByRole('button', { name: secondFile.name, exact: true });
  const firstInfo = page.getByRole('complementary', { name: file.name, exact: true });
  const secondInfo = page.getByRole('complementary', { name: secondFile.name, exact: true });
  await firstTile.click();
  await expect(firstInfo).toHaveCount(0);
  await secondTile.click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Info', exact: true }).click();
  await expect(secondInfo).toBeVisible();
  await firstTile.click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Info', exact: true }).click();
  await expect(secondInfo).toHaveCount(0);
  await expect(firstInfo.getByText(`${folder.name} / ${file.name}`, { exact: true })).toBeVisible();
  await firstInfo.getByRole('button', { name: 'Open file', exact: true }).click();
  await expect(page).toHaveURL(fileUrl);
  await expect(page.getByLabel('Edit file contents')).toHaveValue('synthetic');
});

test('opens and dismisses a file modal while the containing folder is still loading', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  await page.goto(folderUrl);
  const entry = page.getByRole('button', { name: file.name, exact: true });
  const preview = page.getByRole('dialog', { name: file.name });
  await entry.dblclick();
  await expect(page).toHaveURL(fileUrl);
  await expect(preview.getByLabel('Edit file contents')).toHaveValue('synthetic');
  const { promise: listing, resolve: releaseListing } = Promise.withResolvers<void>();
  const { promise: requested, resolve: listingRequested } = Promise.withResolvers<void>();
  await page.route('**/arcdos.files.v1.FileService/ListEntries', async (route) => {
    listingRequested();
    await listing;
    await route.fulfill(wire(ListEntriesResponseSchema, { entries: [file] }));
  }, { times: 1 });
  try {
    await page.reload();
    await requested;
    await expect(preview.getByLabel('Edit file contents')).toHaveValue('synthetic');
    await page.keyboard.press('Escape');
    await expect(preview).toBeHidden();
    await expect(page).toHaveURL(folderUrl);
    await expect(entry).toBeVisible();
  } finally {
    releaseListing();
  }
});

test('searches the shared drive, opens files, edits tags, and shows folder info', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  await page.route(searchRpc, async (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    const headers = await route.request().allHeaders();
    expect(headers.cookie).toContain('arcdos_search_fixture=test-session');
    expect(headers['x-arcdos-request']).toBe('1');
    expect(headers['x-csrf-token']).toBeUndefined();
    expect(headers.authorization).toBeUndefined();
    expect(request.query).toBe('field');
    expect(request.semanticEnabled).toBe(true);
    await route.fulfill(wire(SearchFilesResponseSchema, {
      hits: [
        { entry: file, path: 'Field notes/report.txt', tags: ['sample'] },
        { entry: folder, path: 'Field notes' }
      ],
      hasMore: true
    }));
  });
  await page.route(tagsRpc, async (route) => {
    const request = fromBinary(SetTagsRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    expect(request).toMatchObject({ entryId: file.entryId, expectedRevision: file.revision, tags: ['review', '2026, Q4'] });
    expect((await route.request().allHeaders())['x-arcdos-request']).toBe('1');
    await route.fulfill(wire(SetTagsResponseSchema, { tags: request.tags }));
  });

  await page.goto('/files/');
  await expect(page.getByRole('heading', { name: 'My files' })).toBeVisible();
  const search = page.getByRole('searchbox', { name: 'Search files' });
  await page.keyboard.press('Control+k');
  await expect(search).toBeFocused();
  await search.fill(' field ');
  await expect(page.getByRole('dialog', { name: 'Search workspace' })).toBeVisible();
  await expect(page.getByText('2 matches shown', { exact: true })).toBeVisible();
  await expect(page.getByTitle('Field notes/report.txt', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'report.txt', exact: true }).dblclick();
  const preview = page.getByRole('dialog', { name: 'report.txt' });
  await expect(page).toHaveURL(fileUrl);
  await expect(preview.getByLabel('Edit file contents')).toHaveValue('synthetic');
  await preview.getByRole('button', { name: 'Close preview' }).click();
  await expect(page).toHaveURL(folderUrl);
  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: 'My files' }).click();
  await expect(page).toHaveURL('/files/');

  await page.setViewportSize({ width: 390, height: 844 });
  await openSearch(page);
  await search.fill('field');
  await page.getByRole('button', { name: 'Edit tags for report.txt' }).click();
  const editor = page.getByRole('textbox', { name: 'Tags for report.txt' });
  await expect(editor).toBeFocused();
  await expect(editor).toHaveValue('sample');
  await editor.fill('review\n2026, Q4\nreview');
  await page.getByRole('button', { name: 'Save tags' }).click();
  await expect(page.getByText('Tags review · 2026, Q4')).toBeVisible();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  let folderContentRequests = 0;
  await page.route('**/api/files/v1/fixture-folder/content', (route) => {
    folderContentRequests += 1;
    return route.abort();
  });
  const folderResult = page.getByRole('button', { name: 'Field notes', exact: true });
  const folderDetails = page.getByRole('dialog', { name: 'Field notes', exact: true });
  await folderResult.click();
  await expect(search).toBeVisible();
  await expect(folderDetails).toHaveCount(0);
  await folderResult.click({ button: 'right' });
  await page.getByRole('menu', { name: 'Actions for Field notes' }).getByRole('menuitem', { name: 'Info' }).click();
  await expect(folderDetails).toBeVisible();
  await expect(folderDetails.getByText('Folder', { exact: true })).toBeVisible();
  await expect(page).toHaveURL(/\/files\/$/);
  expect(folderContentRequests).toBe(0);
  await folderDetails.getByRole('button', { name: 'Open folder', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Field notes' })).toBeVisible();
  await expect(page).toHaveURL(/\/files\/Field%20notes$/);
  await expect(search).toHaveCount(0);
  await page.getByRole('button', { name: 'File options', exact: true }).click();
  await expect(page.getByRole('searchbox', { name: 'Filter files' })).toBeVisible();
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Field notes', exact: true })).toBeVisible();
  await expect(page).toHaveURL(/\/files\/Field%20notes$/);
});

test('shows indexing phases and polls less often when idle', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.clock.install();
  await mockWorkspace(page, baseURL);
  const firstResponse = Promise.withResolvers<void>();
  let first = true;
  let unavailable = false;
  let requests = 0;
  let status: MessageInitShape<typeof GetIndexingStatusResponseSchema> = {
    completedItems: 1n, pendingItems: 3n, totalItems: 4n
  };
  await page.route(indexingRpc, async (route) => {
    requests += 1;
    const headers = await route.request().allHeaders();
    expect(headers.cookie).toContain('arcdos_search_fixture=test-session');
    expect(headers['x-arcdos-request']).toBe('1');
    if (first) {
      first = false;
      await firstResponse.promise;
    }
    if (unavailable) {
      await route.fulfill({ status: 503, json: { code: 'unavailable', message: 'Synthetic status outage' } });
    } else {
      await route.fulfill(wire(GetIndexingStatusResponseSchema, status));
    }
  });

  const trigger = page.getByRole('button', { name: 'Indexing status' });
  const details = page.getByRole('region', { name: 'Indexing details' });
  try {
    await page.goto('/files/');
    await expect(page.getByRole('heading', { name: 'My files', exact: true })).toBeVisible();
    await expect(trigger).toHaveAccessibleDescription('Checking indexing…');
    await expect(details).toBeHidden();
    await trigger.press('Enter');
  } finally {
    firstResponse.resolve();
  }

  const progress = details.getByRole('progressbar', { name: 'Indexing progress', includeHidden: true });
  const logo = page.locator('.drive-sidebar .brand-mark');
  await expect(details.getByText('Indexing 1 of 4 items', { exact: true })).toBeVisible();
  await expect(logo).toHaveAttribute('data-busy', 'true');
  await expect.poll(() => logo.evaluate((mark) => mark.getAnimations({ subtree: true })[0]?.playbackRate)).toBeGreaterThan(1);
  await expect(progress).toHaveAttribute('value', '25');
  await expect(progress).toHaveAttribute('max', '100');
  await expect(page.getByText('Shared filesystem', { exact: true })).toHaveCount(0);

  await page.keyboard.press('Escape');
  await expect(details).toBeHidden();
  await page.setViewportSize({ width: 390, height: 844 });
  await trigger.click();
  await expect(progress).toBeInViewport();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);

  status = { scanning: true, completedItems: 1n, pendingItems: 3n, totalItems: 4n };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Scanning files…', { exact: true })).toBeVisible();
  expect(await progress.getAttribute('value')).toBeNull();

  status = { retrying: true, completedItems: 1n, pendingItems: 3n, totalItems: 4n };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Waiting to retry indexing…', { exact: true })).toBeVisible();
  expect(await progress.getAttribute('value')).toBeNull();

  status = { semanticActive: true, completedItems: 4n, totalItems: 4n };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Updating semantic index…', { exact: true })).toBeVisible();
  expect(await progress.getAttribute('value')).toBeNull();

  status = { completedItems: 4n, totalItems: 4n };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Index up to date', { exact: true })).toBeVisible();
  await expect(progress).toHaveCount(0);
  await page.setViewportSize({ width: 1280, height: 800 });
  await expect(logo).not.toHaveAttribute('data-busy', 'true');

  unavailable = true;
  const idleRequests = requests;
  await page.clock.runFor(25_000);
  expect(requests).toBe(idleRequests);
  await page.clock.runFor(5_000);
  await expect(details.getByText('Indexing status unavailable', { exact: true })).toBeVisible();
  await expect(progress).toHaveCount(0);

  unavailable = false;
  status = { semanticActive: true, completedItems: 4n, totalItems: 4n };
  await page.clock.runFor(30_000);
  await expect(details.getByText('Updating semantic index…', { exact: true })).toBeVisible();
  status = { completedItems: 4n, totalItems: 4n };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Index up to date', { exact: true })).toBeVisible({ timeout: 1_000 });
});

test('pauses indexing status polling while the page is hidden and refreshes when visible', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.clock.install();
  await mockWorkspace(page, baseURL);
  let requests = 0;
  await page.route(indexingRpc, (route) => {
    requests += 1;
    return route.fulfill(wire(GetIndexingStatusResponseSchema));
  });
  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Indexing status' })).toHaveAccessibleDescription('Index up to date');
  const beforeHiding = requests;
  expect(beforeHiding).toBeGreaterThan(0);

  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, value: true });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await page.clock.runFor(31_000);
  expect(requests).toBe(beforeHiding);

  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, value: false });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await expect.poll(() => requests).toBe(beforeHiding + 1);
  await page.goto('/');
  const afterLeaving = requests;
  await page.clock.runFor(31_000);
  expect(requests).toBe(afterLeaving);
});

test('switches semantic search on and off for the current query and keeps the choice when clearing', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const requests: { query: string; enabled: boolean | undefined }[] = [];
  await page.route(searchRpc, async (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    requests.push({ query: request.query, enabled: request.semanticEnabled });
    await route.fulfill(wire(SearchFilesResponseSchema, {
      hits: request.semanticEnabled
        ? [{ entry: file, path: 'semantic/report.txt', semanticDistance: 0.18 }]
        : [{ entry: folder, path: 'keyword/Field notes' }]
    }));
  });

  await page.goto('/files/');
  await openSearch(page);
  const search = page.getByRole('searchbox', { name: 'Search files' });
  const toggle = page.getByRole('button', { name: 'Semantic search', exact: true });
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  await expect(toggle).toHaveAttribute('title', /Semantic search on/);
  await search.fill('orchard');
  await expect(page.getByTitle('semantic/report.txt', { exact: true })).toBeVisible();
  await expect(page.getByText('82%', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'orchard', enabled: true });

  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await expect(toggle).toHaveAttribute('title', /Semantic search off/);
  await expect(page.getByTitle('keyword/Field notes', { exact: true })).toBeVisible();
  await expect(page.getByTitle('semantic/report.txt', { exact: true })).toHaveCount(0);
  await expect(page.getByText('82%', { exact: true })).toHaveCount(0);
  await expect(search).toHaveValue('orchard');
  expect(requests.at(-1)).toEqual({ query: 'orchard', enabled: false });

  await toggle.focus();
  await toggle.press('Space');
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByTitle('semantic/report.txt', { exact: true })).toBeVisible();
  await expect(page.getByText('82%', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'orchard', enabled: true });

  await toggle.press('Enter');
  await expect(page.getByTitle('keyword/Field notes', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await expect(search).toHaveValue('');
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await search.fill('updated');
  await expect(page.getByTitle('keyword/Field notes', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'updated', enabled: false });

  await page.getByRole('button', { name: 'Field notes', exact: true }).dblclick();
  await expect(page.getByRole('heading', { name: 'Field notes' })).toBeVisible();
  await openSearch(page);
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await expect(search).toHaveValue('');
  await search.fill('updated');
  await expect(page.getByTitle('keyword/Field notes', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'updated', enabled: false });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(toggle).toBeInViewport();
  await expect(search).toBeInViewport();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await toggle.click();
  await expect(page.getByTitle('semantic/report.txt', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'updated', enabled: true });

  await page.reload();
  await openSearch(page);
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
});

test('discards an in-flight semantic response after switching to keyword-only search', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const semanticResponse = Promise.withResolvers<void>();
  const semanticStarted = Promise.withResolvers<void>();
  const semanticFinished = Promise.withResolvers<void>();
  await page.route(searchRpc, async (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    expect(request.query).toBe('orchard');
    if (request.semanticEnabled) {
      semanticStarted.resolve();
      await semanticResponse.promise;
      try {
        await route.fulfill(wire(SearchFilesResponseSchema, {
          hits: [{ entry: file, path: 'stale-semantic/report.txt' }]
        }));
      } catch {
        // The aborted request may close before Playwright sends the delayed response.
      } finally {
        semanticFinished.resolve();
      }
      return;
    }
    expect(request.semanticEnabled).toBe(false);
    await route.fulfill(wire(SearchFilesResponseSchema));
  });

  await page.goto('/files/');
  await openSearch(page);
  const toggle = page.getByRole('button', { name: 'Semantic search', exact: true });
  try {
    await page.getByRole('searchbox', { name: 'Search files' }).fill('orchard');
    await semanticStarted.promise;
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-pressed', 'false');
    await expect(page.getByText('No matching files or folders.')).toBeVisible();
  } finally {
    semanticResponse.resolve();
  }
  await semanticFinished.promise;
  await expect(page.getByText('No matching files or folders.')).toBeVisible();
  await expect(page.getByTitle('stale-semantic/report.txt')).toHaveCount(0);
});

test('cancels stale search results when the query changes and returns to browsing', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const oldResponse = Promise.withResolvers<void>();
  const oldRequestStarted = Promise.withResolvers<void>();
  const oldRequestFinished = Promise.withResolvers<void>();
  await page.route(searchRpc, async (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    if (request.query === 'old') {
      oldRequestStarted.resolve();
      await oldResponse.promise;
      try {
        await route.fulfill(wire(SearchFilesResponseSchema, { hits: [{ entry: file, path: 'old/report.txt' }] }));
      } catch {
        // Browsers can close an aborted request before Playwright sends its mock response.
      } finally {
        oldRequestFinished.resolve();
      }
      return;
    }
    expect(request.query).toBe('new');
    await route.fulfill(wire(SearchFilesResponseSchema));
  });

  await page.goto('/files/');
  await openSearch(page);
  const search = page.getByRole('searchbox', { name: 'Search files' });
  try {
    await search.fill('old');
    await oldRequestStarted.promise;
    await search.fill('new');
    await expect(page.getByText('No matching files or folders.')).toBeVisible();
  } finally {
    oldResponse.resolve();
  }
  await oldRequestFinished.promise;
  await expect(page.getByText('No matching files or folders.')).toBeVisible();
  await expect(page.getByTitle('old/report.txt')).toHaveCount(0);
  await page.getByRole('button', { name: 'Clear search' }).click();
  await expect(search).toBeFocused();
  await expect(search).toHaveValue('');
  await page.mouse.click(4, 4);
  await expect(search).toHaveCount(0);
  await expect(page.getByRole('heading', { name: 'My files' })).toBeVisible();
  await expect(page.getByRole('searchbox', { name: 'Search workspace', exact: true })).toBeFocused();
});

test('combines modal filters without a query and navigates to a result with the keyboard', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const requests: SearchFilesRequest[] = [];
  await page.route(searchRpc, (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    requests.push(request);
    return route.fulfill(wire(SearchFilesResponseSchema, {
      hits: request.filters?.tags.length === 2 ? [{ entry: file, path: 'Field notes/report.txt', tags: ['review', '2026, Q4'] }] : []
    }));
  });

  await page.goto('/files/Field%20notes');
  const modal = await openSearch(page);
  await modal.getByRole('button', { name: 'Search filters', exact: true }).click();
  await modal.getByRole('button', { name: 'This folder', exact: true }).click();
  await modal.getByRole('button', { name: 'Docs', exact: true }).click();
  await modal.getByLabel('Exact tags').fill('review\n2026, Q4');
  await modal.getByLabel('File extensions').fill('.TXT');
  await modal.getByLabel('Modified from').fill('2026-02-01');
  await modal.getByLabel('Modified through').fill('2026-02-02');
  const bounds = await page.evaluate(() => [Date.parse('2026-02-01T00:00:00') / 1000, Date.parse('2026-02-03T00:00:00') / 1000]);
  await expect.poll(() => requests.at(-1)).toMatchObject({
    query: '',
    filters: {
      folderId: folder.entryId, kind: EntryKind.FILE, tags: ['review', '2026, Q4'], extensions: ['txt'],
      modifiedFromSeconds: BigInt(bounds[0]), modifiedBeforeSeconds: BigInt(bounds[1])
    }
  });

  const result = modal.getByRole('button', { name: 'report.txt', exact: true });
  await expect(result).toBeVisible();
  await modal.getByRole('button', { name: 'Close search filters', exact: true }).click();
  await modal.getByRole('searchbox', { name: 'Search files' }).press('ArrowDown');
  await expect(result).toBeFocused();
  await result.press('Enter');
  await expect(modal).toHaveCount(0);
  await expect(page).toHaveURL(fileUrl);
  await expect(page.getByRole('dialog', { name: 'report.txt' })).toBeVisible();
});

test('follows the system theme, remembers an override, and holds the colorful rim still with reduced motion', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.emulateMedia({ colorScheme: 'dark', reducedMotion: 'no-preference' });
  await mockWorkspace(page, baseURL);
  await page.goto('/files/');
  const appearance = page.getByRole('button', { name: /^Appearance:/ });
  const options = page.getByRole('group', { name: 'Appearance options' });
  const root = page.locator('html');
  await expect(appearance).toHaveAccessibleName('Appearance: System');
  await expect(appearance).toHaveText('');
  const modal = await openSearch(page);
  await expect(modal).toHaveCSS('color', 'rgb(240, 239, 247)');
  await expect(modal).toHaveCSS('animation-name', 'drive-search-sweep');
  await expect(modal).toHaveCSS('animation-duration', '10s');
  const response = Promise.withResolvers<void>();
  await page.route(searchRpc, async (route) => {
    await response.promise;
    await route.fulfill(wire(SearchFilesResponseSchema));
  });
  try {
    await modal.getByRole('searchbox').fill('report');
    await expect(modal).toHaveCSS('animation-duration', '3s');
    await page.emulateMedia({ colorScheme: 'light', reducedMotion: 'no-preference' });
    await expect(modal).toHaveCSS('background-image', /rgb\(85, 203, 189\)/);
    await expect(modal).toHaveCSS('animation-name', 'drive-search-sweep');
    await expect(modal).toHaveCSS('animation-duration', '3s');
  } finally {
    response.resolve();
  }
  await expect(modal).toHaveCSS('animation-duration', '10s');
  const angle = await modal.evaluate((element) => getComputedStyle(element).getPropertyValue('--drive-search-angle'));
  await expect.poll(() => modal.evaluate((element) => getComputedStyle(element).getPropertyValue('--drive-search-angle'))).not.toBe(angle);
  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect(modal).toHaveCSS('animation-name', 'none');
  await expect(modal).toHaveCSS('background-image', /conic-gradient/);
  await page.keyboard.press('Escape');

  await appearance.click();
  await expect(options.getByRole('button', { name: 'System' })).toHaveAttribute('aria-pressed', 'true');
  await options.getByRole('button', { name: 'Light' }).click();
  await expect(root).toHaveAttribute('data-theme', 'light');
  await page.reload();
  await expect(appearance).toHaveAccessibleName('Appearance: Light');
  await expect(root).toHaveCSS('color', 'rgb(36, 48, 42)');
  await appearance.click();
  await options.getByRole('button', { name: 'Dark' }).click();
  await page.goto('/status/');
  await expect(appearance).toHaveAccessibleName('Appearance: Dark');
  await expect(root).toHaveCSS('color', 'rgb(240, 239, 247)');
  await appearance.click();
  await options.getByRole('button', { name: 'System' }).click();
  await page.emulateMedia({ colorScheme: 'light' });
  await expect(root).toHaveCSS('color', 'rgb(36, 48, 42)');
});

test('condenses the sidebar by click, keeps navigation, and remembers the layout', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/files/');
  const sidebar = page.locator('#drive-sidebar');
  const condense = page.getByRole('button', { name: 'Condense sidebar' });
  const expand = page.getByRole('button', { name: 'Expand sidebar' });
  const nav = sidebar.getByRole('navigation', { name: 'Workspace' });
  const sidebarWidth = () => sidebar.evaluate((element) => element.getBoundingClientRect().width);
  await expect(condense).toHaveAttribute('aria-expanded', 'true');
  await expect.poll(sidebarWidth).toBe(212);
  const mark = condense.locator('.brand-mark');
  const panes = mark.locator('[data-glass-pane]');
  const highlights = mark.locator('[data-glass-highlight]');
  await expect(mark.locator('svg')).toBeVisible();
  await panes.first().hover();
  await expect(highlights.first()).toHaveCSS('opacity', '0.84');
  await panes.nth(1).hover();
  await expect(highlights.first()).toHaveCSS('opacity', '0');
  await expect(highlights.nth(1)).toHaveCSS('opacity', '0.84');
  await condense.click();
  await expect(expand).toHaveAttribute('aria-expanded', 'false');
  await expect.poll(sidebarWidth).toBe(70);
  await expect(page.getByRole('separator', { name: 'Resize sidebar' })).toHaveCount(0);
  await nav.getByRole('button', { name: 'Favorites' }).click();
  await expect(nav.getByRole('button', { name: 'Favorites' })).toHaveAttribute('aria-current', 'page');
  await page.reload();
  await expect(expand).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(expand).toBeHidden();
  await page.getByRole('button', { name: 'Workspace menu', exact: true }).click();
  await expect(nav.getByText('Favorites', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Close workspace menu' }).click();
  await page.setViewportSize({ width: 1280, height: 800 });
  await expand.press('Enter');
  await expect(condense).toBeFocused();
  await expect.poll(sidebarWidth).toBe(212);
});

test('shows face counts, worker outages and recovery in the indexing indicator', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.clock.install();
  await mockWorkspace(page, baseURL);
  let requests = 0;
  let status: MessageInitShape<typeof GetIndexingStatusResponseSchema> = {
    completedItems: 4n, totalItems: 4n,
    faceScanning: { workerStatus: FaceWorkerStatus.CHECKING }
  };
  await page.route(indexingRpc, route => {
    requests += 1;
    return route.fulfill(wire(GetIndexingStatusResponseSchema, status));
  });
  await page.goto('/files/');
  const trigger = page.getByRole('button', { name: 'Indexing status' });
  const details = page.getByRole('region', { name: 'Indexing details' });
  await expect(trigger).toHaveAccessibleDescription('Content index up to date. Face worker: Connecting…');
  await expect(details).toBeHidden();
  await trigger.hover();
  await expect(details.getByText('Face worker: Connecting…', { exact: true })).toBeVisible();
  await expect(details.getByText('Checking face counts…', { exact: true })).toBeVisible();
  const logo = page.locator('.drive-sidebar .brand-mark');
  await expect(logo).toHaveAttribute('data-busy', 'true');
  status.faceScanning = { workerStatus: FaceWorkerStatus.READY };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Checking face counts…', { exact: true })).toBeVisible();
  status = { completedItems: 4n, totalItems: 4n, faceScanning: {
    workerStatus: FaceWorkerStatus.READY, countsReady: true, active: true,
    processedFiles: 2n, pendingFiles: 1n, failedFiles: 1n, detectedFaces: 5n,
    unsupportedFiles: 23n, oversizedFiles: 8n, pausedFiles: 1n, maxFileBytes: 100_000_000n
  } };
  await page.clock.runFor(2_000);
  const counts = details.getByLabel('Face scanning counts');
  await expect(details.getByText('Face worker: Scanning', { exact: true })).toBeVisible();
  await expect(details.getByText('4 eligible files · Open only', { exact: true })).toBeVisible();
  await expect(details.getByText('Skipped: 23 unsupported · 8 at or above 100 MB · 1 paused', { exact: true })).toBeVisible();
  for (const text of ['2 processed', '1 pending', '1 failed', '5 faces']) {
    await expect(counts.getByText(text, { exact: true })).toBeVisible();
  }
  const progress = details.getByRole('progressbar', { name: 'Face scanning progress' });
  await expect(progress).toHaveAttribute('value', '50');
  await page.mouse.move(900, 200);
  await page.clock.runFor(200);
  await expect(details).toBeHidden();
  await trigger.click();
  await page.mouse.move(250, 200);
  await page.clock.runFor(200);
  await expect(details).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(counts).toBeInViewport();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  status.faceScanning = { ...status.faceScanning, workerStatus: FaceWorkerStatus.UNAVAILABLE, active: false };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Face worker: Unavailable · retrying', { exact: true })).toBeVisible();
  await expect(counts.getByText('1 failed', { exact: true })).toBeVisible();
  status.faceScanning = { workerStatus: FaceWorkerStatus.READY, countsReady: true,
    processedFiles: 4n, detectedFaces: 9n };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Face worker: Ready', { exact: true })).toBeVisible();
  for (const text of ['4 processed', '0 pending', '0 failed', '9 faces']) {
    await expect(counts.getByText(text, { exact: true })).toBeVisible();
  }
  await expect(progress).toHaveCount(0);
  await expect(logo).not.toHaveAttribute('data-busy', 'true');
  await page.keyboard.press('Escape');
  await expect(details).toBeHidden();
  const idleRequests = requests;
  await page.clock.runFor(25_000);
  expect(requests).toBe(idleRequests);
  await page.clock.runFor(5_000);
  await expect.poll(() => requests).toBeGreaterThan(idleRequests);
});

test('distinguishes missing face models from an unconfigured worker without invented counts', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.clock.install();
  await mockWorkspace(page, baseURL);
  let workerStatus = FaceWorkerStatus.NOT_CONFIGURED;
  await page.route(indexingRpc, route => route.fulfill(wire(GetIndexingStatusResponseSchema, {
    faceScanning: { workerStatus }
  })));
  await page.goto('/files/');
  const details = page.getByRole('region', { name: 'Indexing details' });
  await page.getByRole('button', { name: 'Indexing status' }).press('Enter');
  await expect(details.getByText('Face worker: Not configured', { exact: true })).toBeVisible();
  await expect(details.getByLabel('Face scanning counts')).toHaveCount(0);
  workerStatus = FaceWorkerStatus.MODELS_UNAVAILABLE;
  await page.clock.runFor(30_000);
  await expect(details.getByText('Face worker: Models unavailable or disabled', { exact: true })).toBeVisible();
  await expect(details.getByLabel('Face scanning counts')).toHaveCount(0);
});

test('shows Florence-2 counts on hover and keeps the failed total after the queue finishes', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await page.clock.install();
  await mockWorkspace(page, baseURL);
  let captionScanning = {
    workerStatus: CaptionWorkerStatus.READY, countsReady: true, active: true,
    processedFiles: 12n, pendingFiles: 7n, skippedFiles: 3n, failedFiles: 1n
  };
  await page.route(indexingRpc, route => route.fulfill(wire(GetIndexingStatusResponseSchema, { captionScanning })));
  await page.goto('/files/');
  const trigger = page.getByRole('button', { name: 'Indexing status' });
  const details = page.getByRole('region', { name: 'Indexing details' });
  await expect(trigger).toHaveAccessibleDescription('Content index up to date. Florence-2: Scanning');
  await expect(details).toBeHidden();
  await trigger.hover();
  const counts = details.getByLabel('Florence-2 scanning counts');
  for (const text of ['12 processed', '7 pending', '3 skipped', '1 failed']) {
    await expect(counts.getByText(text, { exact: true })).toBeVisible();
  }
  const progress = details.getByRole('progressbar', { name: 'Florence-2 scanning progress' });
  await expect(progress).toHaveAttribute('value', '65');
  captionScanning = { ...captionScanning, active: false, processedFiles: 19n, pendingFiles: 0n };
  await page.clock.runFor(2_000);
  await expect(details.getByText('Florence-2: Ready', { exact: true })).toBeVisible();
  await expect(counts.getByText('19 processed', { exact: true })).toBeVisible();
  await expect(counts.getByText('1 failed', { exact: true })).toBeVisible();
  await expect(progress).toHaveCount(0);
  await expect(page.locator('.drive-sidebar .brand-mark')).not.toHaveAttribute('data-busy', 'true');
});

test('keeps one workspace, query, camera and selection across List, Split and Map', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  await page.setViewportSize({ width: 1300, height: 900 });
  await page.emulateMedia({ reducedMotion: 'reduce', colorScheme: 'light' });
  const files = Array.from({ length: 42 }, (_, index) => {
    const name = ['Coastal survey brief.pdf', 'Shoreline observations.md', 'Coastal survey report.pdf',
      'Tide measurements.csv', 'North bay transects.xlsx', 'Field recording.wav', 'Coastal erosion notes.txt',
      'Survey route.geojson'][index] ?? `Observation ${index}.pdf`;
    return {
      entry: { ...file, entryId: String(index), name }, path: '/Research/Coast/' + name,
      position: { space: VectorSpace.TEXT, modelId: 'text', x: Math.cos(index * 2.4) * Math.sqrt(index),
        y: Math.sin(index * 2.4) * Math.sqrt(index), z: Math.sin(index) }
    };
  });
  await page.route('**/api/files/v1/2/content', route => route.fulfill({ contentType: 'application/pdf', body: samplePdf() }));
  let catalogs = 0;
  let searches = 0;
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', route => {
    catalogs++;
    return route.fulfill(wire(ListVectorFilesResponseSchema, { files }));
  });
  await page.route(searchRpc, route => {
    searches++;
    return route.fulfill(wire(SearchFilesResponseSchema, {
      hits: files.map((item, index) => ({ ...item, semanticDistance: 0.02 + index / 50 }))
    }));
  });
  await page.goto('/files/');
  const header = page.locator('.drive-top');
  await expect(header.getByRole('button', { name: 'File map' })).toHaveCount(0);
  await header.getByRole('searchbox', { name: 'Search workspace' }).fill('coastal');
  const dialog = page.getByRole('dialog', { name: 'Search workspace' });
  const input = dialog.getByRole('searchbox');
  await expect(input).toBeFocused();
  await expect(input).toHaveValue('coastal');
  await input.press('End');
  await input.pressSequentially(' survey');
  const layout = (name: string) => dialog.getByRole('button', { name, exact: true });
  await expect(layout('Split')).toHaveAttribute('aria-pressed', 'true');
  await expect(dialog.getByText('42 matches')).toBeVisible();
  const row = layout('Coastal survey report.pdf');
  await row.hover();
  const canvas = dialog.locator('.map-pane canvas');
  await expect(canvas).toHaveCSS('opacity', '1');
  await row.click();
  const preview = dialog.getByRole('region', { name: 'Selected file' });
  await expect(preview.getByRole('img', { name: /page 1/ })).toBeVisible();
  expect((await canvas.boundingBox())!.x).toBeLessThan((await row.boundingBox())!.x);
  expect((await row.boundingBox())!.x).toBeLessThan((await preview.boundingBox())!.x);
  await preview.getByRole('button', { name: 'Next PDF page' }).click();
  await expect(preview.getByRole('img', { name: /page 2/ })).toBeVisible();
  await layout('Map').click();
  await expect(dialog.getByRole('region', { name: 'Selected file' })).toContainText('Coastal survey report.pdf');
  // Compare camera positions independently of asynchronous PDF thumbnails.
  await layout('Thumbnails').click();
  await canvas.press('ArrowLeft');
  await input.focus();
  await expect(input).toBeInViewport();
  const mapSnapshot = async () => {
    const { x, y, width, height } = (await canvas.boundingBox())!;
    // Exclude the toolbar, whose hover state depends on the last layout action.
    const pixels = await page.screenshot({ clip: { x, y: y + 60, width, height: height - 60 } });
    return createHash('sha256').update(pixels).digest('hex');
  };
  const before = await mapSnapshot();
  await layout('List').click();
  await expect(canvas).toBeHidden();
  await expect(row).toBeVisible();
  await layout('Split').click();
  await layout('Map').click();
  await input.focus();
  await expect(input).toHaveValue('coastal survey');
  await expect(dialog.getByRole('region', { name: 'Selected file' })).toContainText('Coastal survey report.pdf');
  await expect(canvas).toHaveCSS('opacity', '1');
  await expect.poll(mapSnapshot).toBe(before);
  await page.setViewportSize({ width: 430, height: 932 });
  await expect(preview.getByRole('img', { name: /page 2/ })).toBeInViewport();
  expect((await canvas.boundingBox())!.y).toBeLessThan((await preview.boundingBox())!.y);
  await expect(preview.getByRole('navigation', { name: 'PDF pages' })).toBeHidden();
  const grip = (await preview.getByRole('button', { name: 'Resize file preview' }).boundingBox())!;
  const height = (await preview.boundingBox())!.height;
  await page.mouse.move(grip.x + 10, grip.y + 5);
  await page.mouse.down();
  await page.mouse.move(grip.x + 10, grip.y - 65);
  await page.mouse.up();
  await expect.poll(async () => (await preview.boundingBox())!.height).toBeGreaterThan(height + 50);
  await preview.getByRole('button', { name: 'Previous PDF page' }).click();
  await expect(preview.getByRole('img', { name: /page 1/ })).toBeVisible();
  await layout('Dismiss selection').click();
  await expect(preview).toBeHidden();
  await layout('Clear search').click();
  await expect(dialog.getByText('42 files')).toBeVisible();
  expect([catalogs, searches]).toEqual([1, 1]);
});

test('resizes search and File map from the corner and restores their initial sizes', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', route =>
    route.fulfill(wire(ListVectorFilesResponseSchema)));
  await page.goto('/files/');
  const search = await openSearch(page);
  async function checkResize(dialog: Locator, label: string) {
    const handle = dialog.getByRole('button', { name: label, exact: true });
    const initial = (await dialog.boundingBox())!;
    const corner = (await handle.boundingBox())!;
    await page.mouse.move(corner.x + 10, corner.y + 10);
    await page.mouse.down();
    await page.mouse.move(corner.x - 50, corner.y - 30, { steps: 4 });
    await page.mouse.up();
    await expect(dialog).toHaveCSS('width', `${initial.width - 120}px`);
    await expect(dialog).toHaveCSS('height', `${initial.height - 80}px`);
    await handle.press('ArrowRight');
    await expect(dialog).toHaveCSS('width', `${initial.width - 96}px`);
    await handle.press('Enter');
    expect(await dialog.boundingBox()).toEqual(initial);
  }
  await checkResize(search, 'Resize search dialog');
  await search.getByRole('button', { name: 'Map', exact: true }).click();
  await checkResize(page.getByRole('dialog', { name: 'Search workspace' }), 'Resize search dialog');
});

test('excludes paused files and folders from People and Pets while keeping regular Photos', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const files = ['file', 'folder', 'allowed'].map((id, index) => ({
    entry: { ...file, entryId: id, name: id + '.jpg', faceMatchingDisabled: index === 0, faceMatchingDisabledByParent: index === 1 },
    path: id + '.jpg',
    faces: [{ faceId: id, groupId: 'common', groupName: 'Maya' },
      { faceId: 'extra-' + id, groupId: id, groupName: id }],
    animalTypes: index === 2 ? ['dog'] : ['dog', 'cat']
  }));
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', route =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files })));
  const covers: string[] = [];
  await page.route('**/arcdos.search.v1.SearchService/GetPhotoFaces', route => {
    covers.push(fromBinary(GetPhotoFacesRequestSchema, route.request().postDataBuffer()!).entryId);
    return route.fulfill(wire(GetPhotoFacesResponseSchema, { scanComplete: true }));
  });
  await page.goto('/files/?view=photos');
  const menu = page.getByRole('group', { name: 'Photos submenu' });
  const gallery = page.getByRole('region', { name: 'Photo gallery' });
  for (const { entry } of files) await expect(gallery.getByRole('button', { name: entry.name, exact: true })).toBeVisible();
  await menu.getByRole('button', { name: 'People', exact: true }).click();
  const people = page.getByLabel('Detected people', { exact: true });
  await expect(people.getByRole('button')).toHaveCount(2);
  await expect(people.getByRole('button', { name: 'Maya, 1 file' })).toBeVisible();
  await expect.poll(() => covers).toEqual(['allowed', 'allowed']);
  await menu.getByRole('button', { name: 'Pets', exact: true }).click();
  const pets = page.getByLabel('Detected animals', { exact: true }).getByRole('button');
  await expect(pets).toHaveCount(1);
  await expect(pets).toHaveAccessibleName('Dog, 1 file');
  await pets.click();
  await expect(gallery.getByRole('button', { name: 'allowed.jpg', exact: true })).toBeVisible();
  await expect(gallery.getByRole('button', { name: /^(file|folder)\.jpg$/ })).toHaveCount(0);
});

test('buffers two screens of people and loads more faces on scroll and resize', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  await page.setViewportSize({ width: 1280, height: 720 });
  const files = Array.from({ length: 240 }, (_, index) => ({
    entry: { ...file, name: `face-${index}.jpg`, entryId: `photo-${index}` },
    path: `face-${index}.jpg`,
    faces: [{ faceId: `face-${index}`, groupId: `group-${index}` }]
  }));
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', route =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files })));
  const covers: string[] = [];
  await page.route('**/arcdos.search.v1.SearchService/GetPhotoFaces', route => {
    covers.push(fromBinary(GetPhotoFacesRequestSchema, route.request().postDataBuffer()!).entryId);
    return route.fulfill(wire(GetPhotoFacesResponseSchema, { scanComplete: true }));
  });
  await page.goto('/files/?view=photos');
  await page.getByRole('group', { name: 'Photos submenu' }).getByRole('button', { name: 'People', exact: true }).click();
  const gallery = page.getByLabel('Detected people', { exact: true });
  const tiles = gallery.getByRole('button');
  const buffered = () => gallery.evaluate(node => (node.scrollHeight - node.scrollTop) / node.clientHeight);
  await expect.poll(buffered).toBeGreaterThanOrEqual(2);
  const initial = await tiles.count();
  expect(initial).toBeGreaterThan(24);
  expect(initial).toBeLessThan(files.length);
  await expect.poll(() => covers.length).toBe(initial);
  await page.setViewportSize({ width: 1280, height: 1024 });
  await expect.poll(() => tiles.count()).toBeGreaterThan(initial);
  const resized = await tiles.count();
  await gallery.evaluate(node => { node.scrollTop = node.clientHeight; });
  await expect.poll(() => tiles.count()).toBeGreaterThan(resized);
  await expect.poll(buffered).toBeGreaterThanOrEqual(2);
  const loaded = await tiles.count();
  await gallery.evaluate(node => { node.scrollTop = 0; });
  await expect(tiles).toHaveCount(loaded);
  await expect.poll(() => covers.length).toBe(loaded);
  expect(new Set(covers).size).toBe(loaded);
});

test('merges one pet or multiple people into an existing group', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const rows = ['one.jpg', 'two.jpg', 'three.jpg'].map((name, index) => ({
    entry: { ...file, name, entryId: `merge-file-${index}` },
    path: name,
    faces: [{ faceId: `face-${index}`, groupId: `person-${index}`, groupName: ['Maya', 'First', 'Second'][index] }],
    pets: [{ faceId: `pet-${index}`, groupId: `animal-${index}`, groupName: ['Milo', 'New cat', 'Other'][index], animalType: 'cat' }],
    animalTypes: ['cat']
  }));
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', route =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files: rows })));
  await page.route('**/arcdos.search.v1.SearchService/GetPhotoFaces', route =>
    route.fulfill(wire(GetPhotoFacesResponseSchema)));
  const merges: string[] = [];
  await page.route('**/arcdos.search.v1.SearchService/UpdatePhotoFace', route => {
    const request = fromBinary(UpdatePhotoFaceRequestSchema, route.request().postDataBuffer()!);
    if (request.change.case !== 'mergeGroups') throw new Error('Expected a merge');
    const { targetGroupId, groupIds, name } = request.change.value;
    const pets = targetGroupId === 'animal-0';
    const field = pets ? 'pets' : 'faces';
    expect(name).toBe('');
    expect([...groupIds].sort()).toEqual(pets ? ['animal-1'] : ['person-1', 'person-2']);
    const destination = rows[0][field][0];
    for (const row of rows) {
      for (const face of row[field]) {
        if (groupIds.includes(face.groupId)) {
          face.groupId = destination.groupId;
          face.groupName = destination.groupName;
        }
      }
    }
    merges.push(targetGroupId);
    return route.fulfill(wire(UpdatePhotoFaceResponseSchema, { face: rows[1][field][0] }));
  });
  const submenu = page.getByRole('group', { name: 'Photos submenu' });
  const merge = async (target: string) => {
    await page.getByRole('menuitem', { name: 'Merge into existing group', exact: true }).click();
    const dialog = page.getByRole('dialog', { name: 'Merge into existing group' });
    await dialog.getByLabel('Destination group').selectOption(target);
    await dialog.getByRole('button', { name: 'Merge', exact: true }).click();
  };
  await page.goto('/files/?view=photos&photos=pets');
  await page.getByRole('button', { name: 'New cat, 1 file', exact: true }).click({ button: 'right' });
  await merge('animal-0');
  await expect(page.getByRole('button', { name: 'Milo, 2 files', exact: true })).toBeVisible();
  await submenu.getByRole('button', { name: 'People', exact: true }).click();
  await page.getByRole('button', { name: 'First, 1 file', exact: true }).click({ modifiers: ['ControlOrMeta'] });
  const second = page.getByRole('button', { name: 'Second, 1 file', exact: true });
  await second.click({ modifiers: ['ControlOrMeta'] });
  await second.click({ button: 'right' });
  await merge('person-0');
  await expect(page.getByRole('button', { name: 'Maya, 3 files', exact: true })).toBeVisible();
  expect(merges).toEqual(['animal-0', 'person-0']);
});

test('browses named people and detected animals by file count and opens matching photos', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const photos = ['one.jpg', 'two.jpg', 'three.jpg', 'four.jpg'].map((name, index) => ({
    ...file, name, entryId: `subjects-${index}`
  }));
  const face = (id: string, groupId: string, groupName = '', hidden = false) => ({
    faceId: id, groupId, groupName, hidden
  });
  const fixtures = [
    { faces: [face('maya1', 'maya', 'Maya'), face('maya2', 'maya', 'Maya'), face('u1', 'unnamed')], animalTypes: ['dog', 'cat'] },
    { faces: [face('maya3', 'maya', 'Maya'), face('u2', 'unnamed')], animalTypes: ['dog'] },
    { faces: [face('amos1', 'amos', 'Amos'), face('u3', 'unnamed')], animalTypes: [] },
    { faces: [face('private', 'private', 'Private', true)], animalTypes: [] }
  ];
  await page.route('**/arcdos.search.v1.SearchService/ListVectorFiles', route =>
    route.fulfill(wire(ListVectorFilesResponseSchema, { files: photos.map((entry, index) => ({
      entry, path: entry.name, imageTopic: index === 0 ? 'Garden' : 'Indoors', ...fixtures[index]
    })) })));
  await page.route(searchRpc, (route) => {
    const request = fromBinary(SearchFilesRequestSchema, route.request().postDataBuffer()!);
    expect(request.semanticEnabled).toBe(true);
    return route.fulfill(wire(SearchFilesResponseSchema, {
      hits: request.query === 'orchard' ? [{ entry: photos[1], path: photos[1].name }] : []
    }));
  });
  await page.route('**/arcdos.search.v1.SearchService/GetPhotoFaces', route => {
    const request = fromBinary(GetPhotoFacesRequestSchema, route.request().postDataBuffer()!);
    expect(request.omitGroups).toBe(true);
    const index = photos.findIndex(photo => photo.entryId === request.entryId);
    expect(index).toBeGreaterThanOrEqual(0);
    return route.fulfill(wire(GetPhotoFacesResponseSchema, { faces: fixtures[index].faces, scanComplete: true }));
  });
  let groupEdits = 0;
  await page.route('**/arcdos.search.v1.SearchService/UpdatePhotoFace', route => {
    const request = fromBinary(UpdatePhotoFaceRequestSchema, route.request().postDataBuffer()!);
    const { change } = request;
    expect(request).toMatchObject({
      entryId: photos[0].entryId, expectedRevision: photos[0].revision,
      faceId: change.case === 'mergeGroups' ? 'u1' : 'maya1'
    });
    groupEdits += 1;
    if (change.case === 'groupName') {
      expect(request.expectedGroupId).toBe('maya');
      expect(change.value).toBe('Mara');
      for (const fixture of fixtures) {
        fixture.faces = fixture.faces.map(item => item.groupId === 'maya' ? { ...item, groupName: change.value } : item);
      }
    } else if (change.case === 'mergeGroups') {
      expect(request.expectedGroupId).toBe('unnamed');
      expect(change.value).toMatchObject({ groupIds: ['amos', 'unnamed'], name: 'Garden group' });
      for (const fixture of fixtures) {
        fixture.faces = fixture.faces.map(item => change.value.groupIds.includes(item.groupId)
          ? { ...item, groupId: 'merged', groupName: change.value.name } : item);
      }
    } else {
      expect(change).toEqual({ case: 'ungroup', value: 'maya' });
      for (const fixture of fixtures) {
        fixture.faces = fixture.faces.map(item => item.groupId === 'maya' ? { ...item, groupId: `split-${item.faceId}`, groupName: '' } : item);
      }
    }
    return route.fulfill(wire(UpdatePhotoFaceResponseSchema, {
      face: fixtures[0].faces.find(item => item.faceId === request.faceId)
    }));
  });

  await page.goto('/files/?view=photos');
  const menu = page.getByRole('group', { name: 'Photos submenu' });
  const gallery = page.getByRole('region', { name: 'Photo gallery' });
  async function expectNoCanvasCreation() {
    await gallery.dispatchEvent('contextmenu', { bubbles: true, cancelable: true, button: 2 });
    await expect(page.getByRole('menu', { name: 'Folder actions' })).toBeHidden();
  }
  await menu.getByRole('button', { name: 'People', exact: true }).click();
  const top = page.locator('.drive-top');
  const query = top.getByRole('searchbox', { name: 'Search photos', exact: true });
  const matchContent = top.getByRole('button', { name: 'Match image content', exact: true });
  await expect(query).toBeVisible();
  await expect(matchContent).toBeVisible();
  const people = page.getByLabel('Detected people', { exact: true }).getByRole('button');
  await expect(people.locator('.face-tile-name')).toHaveText(['Maya', 'Amos', /Unnamed person \d+/]);
  await expectNoCanvasCreation();
  await expect(people.locator('.face-tile-count')).toHaveText(['2', '1', '3']);
  await expect(people.first()).toHaveAccessibleName('Maya, 2 files');
  await expect(people.first()).toHaveCSS('border-top-width', '0px');
  await expect(people.first().locator('.face-tile-picture')).toHaveCSS('aspect-ratio', '4 / 5');
  const count = await people.first().getByText('2', { exact: true }).boundingBox();
  const name = await people.first().getByText('Maya', { exact: true }).boundingBox();
  if (!count || !name) throw new Error('Expected the caption columns to be visible.');
  expect(count.x + count.width).toBeLessThan(name.x);
  await matchContent.click();
  await query.fill('Amos');
  await expect(people.first()).toHaveAccessibleName('Amos, 1 file');
  await expect(people.getByText('Maya', { exact: true })).toHaveCount(0);
  await query.clear();
  await setPhotoFilter(page, 'Category', 'topic:garden');
  await expect(people.first()).toHaveAccessibleName('Maya, 1 file');
  await people.first().click();
  await expect(gallery.getByRole('button', { name: 'one.jpg', exact: true })).toBeVisible();
  await expectNoCanvasCreation();
  await expect(gallery.getByRole('region', { name: 'File entries' })).not.toHaveAttribute('aria-keyshortcuts');
  await expect(gallery.getByRole('button', { name: 'two.jpg', exact: true })).toHaveCount(0);
  await setPhotoFilter(page, 'Category', '');
  await expect(gallery.getByRole('button', { name: 'two.jpg', exact: true })).toBeVisible();
  await expect(gallery.getByRole('button', { name: 'three.jpg', exact: true })).toHaveCount(0);
  await page.getByRole('button', { name: 'All people' }).click();
  await expect(people).toHaveCount(3);

  await menu.getByRole('button', { name: 'Pets', exact: true }).click();
  await expect(query).toBeVisible();
  await expect(top.getByRole('button', { name: 'Photo filters', exact: true })).toBeVisible();
  const animals = page.getByLabel('Detected animals', { exact: true }).getByRole('button');
  await query.fill('cat');
  await expect(animals.locator('.face-tile-name')).toHaveText(['Cat', 'Dog']);
  await expect(animals.locator('.face-tile-count')).toHaveText(['1', '1']);
  await matchContent.click();
  await query.fill('orchard');
  await expect(animals.locator('.face-tile-name')).toHaveText(['Dog']);
  await expect(animals.locator('.face-tile-count')).toHaveText(['1']);
  await query.clear();
  await expect(animals.locator('.face-tile-name')).toHaveText(['Dog', 'Cat']);
  await expectNoCanvasCreation();
  await expect(animals.locator('.face-tile-count')).toHaveText(['2', '1']);
  await expect(animals.nth(1)).toHaveAccessibleName('Cat, 1 file');
  await expect(animals.first()).toHaveCSS('border-top-width', '0px');
  await expect(animals.first().locator('.face-tile-picture')).toHaveCSS('aspect-ratio', '4 / 5');
  await animals.nth(1).click();
  await expect(gallery.getByRole('button', { name: 'one.jpg', exact: true })).toBeVisible();
  await expectNoCanvasCreation();
  await expect(gallery.getByRole('region', { name: 'File entries' })).not.toHaveAttribute('aria-keyshortcuts');
  await expect(gallery.getByRole('button', { name: 'two.jpg', exact: true })).toHaveCount(0);
  await page.getByRole('button', { name: 'All pets' }).click();
  await expect(animals).toHaveCount(2);

  await menu.getByRole('button', { name: 'People', exact: true }).click();
  await people.first().press('Shift+F10');
  const renameMenu = page.getByRole('menu', { name: 'Actions for Maya' });
  await expect(renameMenu.getByRole('menuitem', { name: 'Rename' })).toBeFocused();
  await renameMenu.getByRole('menuitem', { name: 'Rename' }).press('Enter');
  const rename = page.getByRole('dialog', { name: 'Rename face group' });
  await expect(rename.getByLabel('Group name')).toHaveValue('Maya');
  await rename.getByLabel('Group name').fill('Mara');
  await rename.getByRole('button', { name: 'Save name' }).click();
  const renamed = gallery.getByRole('button', { name: 'Mara, 2 files', exact: true });
  await expect(renamed).toBeVisible();
  const openUngroup = async () => {
    await renamed.click({ button: 'right' });
    await page.getByRole('menu', { name: 'Actions for Mara' }).getByRole('menuitem', { name: 'Ungroup' }).click();
  };
  await openUngroup();
  const ungroup = page.getByRole('dialog', { name: 'Ungroup faces' });
  await ungroup.getByRole('button', { name: 'Cancel' }).click();
  expect(groupEdits).toBe(1);
  await openUngroup();
  await ungroup.getByRole('button', { name: 'Ungroup', exact: true }).click();
  await expect(renamed).toHaveCount(0);
  await expect(people).toHaveCount(5);
  await expect(people.locator('.face-tile-count')).toHaveText(['1', '3', '1', '1', '1']);
  expect(groupEdits).toBe(2);

  const amos = people.first();
  const unnamed = people.nth(1);
  await amos.click({ modifiers: ['ControlOrMeta'] });
  await unnamed.click({ modifiers: ['ControlOrMeta'] });
  await expect(amos).toHaveAttribute('aria-pressed', 'true');
  await expect(unnamed).toHaveAttribute('aria-pressed', 'true');
  await unnamed.click({ button: 'right' });
  await page.getByRole('menu', { name: 'Actions for selected people' }).getByRole('menuitem', { name: 'Merge into named group' }).click();
  const merge = page.getByRole('dialog', { name: 'Merge face groups' });
  await merge.getByLabel('Group name').fill('Garden group');
  await merge.getByRole('button', { name: 'Merge', exact: true }).click();
  await expect(people.first()).toHaveAccessibleName('Garden group, 3 files');
  await expect(people).toHaveCount(4);
  await expect(people.first()).toHaveAttribute('aria-pressed', 'false');
  expect(groupEdits).toBe(3);
});
