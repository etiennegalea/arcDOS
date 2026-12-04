import { create, fromBinary, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { expect, test, type Page } from '@playwright/test';
import {
  EntryKind, EntrySchema, GetEntryRequestSchema, GetEntryResponseSchema, ListChangesResponseSchema,
  ListEntriesResponseSchema
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import {
  GetIndexingStatusResponseSchema, SearchFilesRequestSchema, SearchFilesResponseSchema,
  SetTagsRequestSchema, SetTagsResponseSchema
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
    return route.fulfill(wire(GetEntryResponseSchema, { entry: request.entryId === folder.entryId ? folder : root }));
  });
  await page.route('**/arcdos.files.v1.FileService/ListEntries', (route) => route.fulfill(wire(ListEntriesResponseSchema)));
  await page.route('**/arcdos.files.v1.FileService/ListChanges', (route) => route.fulfill(wire(ListChangesResponseSchema)));
  await page.route(indexingRpc, (route) => route.fulfill(wire(GetIndexingStatusResponseSchema)));
  await page.route('**/api/files/v1/fixture-file/content', (route) => route.fulfill({
    body: 'synthetic', contentType: 'text/plain'
  }));
}

test('searches the shared drive, previews files, edits tags, and opens folders', async ({ page, baseURL }) => {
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
  await expect(page.getByRole('heading', { name: 'Search results' })).toBeVisible();
  await expect(page.getByText('2 matches shown. Refine your search to find more.')).toBeVisible();
  await expect(page.getByText('Field notes/report.txt', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'report.txt', exact: true }).click();
  const preview = page.getByRole('complementary', { name: 'report.txt' });
  await expect(preview.getByLabel('File contents')).toHaveText('synthetic');
  await preview.getByRole('button', { name: 'Close preview' }).click();

  await page.setViewportSize({ width: 390, height: 844 });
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
  await page.getByRole('button', { name: 'Field notes', exact: true }).click();
  const folderDetails = page.getByRole('complementary', { name: 'Field notes', exact: true });
  await expect(folderDetails).toBeVisible();
  await expect(folderDetails.getByText('Folder', { exact: true })).toBeVisible();
  await expect(page).toHaveURL(/\/files\/$/);
  expect(folderContentRequests).toBe(0);
  await folderDetails.getByRole('button', { name: 'Open folder', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Field notes' })).toBeVisible();
  await expect(page).toHaveURL(/\/files\/fixture-folder$/);
  await expect(search).toHaveValue('');
  await expect(page.getByRole('searchbox', { name: 'Filter files' })).toBeVisible();
  await page.reload();
  await expect(page.getByRole('heading', { name: 'Field notes', exact: true })).toBeVisible();
  await expect(page).toHaveURL(/\/files\/fixture-folder$/);
});

test('shows real indexing phases and progress while browsing and searching', async ({ page, baseURL }) => {
  test.setTimeout(45_000);
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockWorkspace(page, baseURL);
  const firstResponse = Promise.withResolvers<void>();
  let first = true;
  let unavailable = false;
  let status: MessageInitShape<typeof GetIndexingStatusResponseSchema> = {
    completedItems: 1n, pendingItems: 3n, totalItems: 4n
  };
  await page.route(indexingRpc, async (route) => {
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
  await page.route(searchRpc, (route) => route.fulfill(wire(SearchFilesResponseSchema)));

  try {
    await page.goto('/files/');
    await expect(page.getByRole('heading', { name: 'My files', exact: true })).toBeVisible();
    await expect(page.getByText('Checking indexing…', { exact: true })).toBeVisible();
  } finally {
    firstResponse.resolve();
  }

  const progress = page.getByRole('progressbar', { name: 'Indexing progress' });
  await expect(page.getByText('Indexing 1 of 4 items', { exact: true })).toBeVisible();
  await expect(progress).toHaveAttribute('value', '25');
  await expect(progress).toHaveAttribute('max', '100');
  await expect(page.getByText('Shared filesystem', { exact: true })).toHaveCount(0);

  await page.getByRole('searchbox', { name: 'Search files' }).fill('orchard');
  await expect(page.getByRole('heading', { name: 'Search results' })).toBeVisible();
  await expect(progress).toBeVisible();
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(progress).toBeInViewport();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);

  status = { scanning: true, completedItems: 1n, pendingItems: 3n, totalItems: 4n };
  await expect(page.getByText('Scanning files…', { exact: true })).toBeVisible();
  expect(await progress.getAttribute('value')).toBeNull();

  status = { retrying: true, completedItems: 1n, pendingItems: 3n, totalItems: 4n };
  await expect(page.getByText('Waiting to retry indexing…', { exact: true })).toBeVisible();
  expect(await progress.getAttribute('value')).toBeNull();

  status = { semanticActive: true, completedItems: 4n, totalItems: 4n };
  await expect(page.getByText('Updating semantic index…', { exact: true })).toBeVisible();
  expect(await progress.getAttribute('value')).toBeNull();

  status = { completedItems: 4n, totalItems: 4n };
  await expect(page.getByText('Index up to date', { exact: true })).toBeVisible();
  await expect(progress).toHaveCount(0);

  unavailable = true;
  await expect(page.getByText('Indexing status unavailable', { exact: true })).toBeVisible();
  await expect(progress).toHaveCount(0);

  unavailable = false;
  await expect(page.getByText('Index up to date', { exact: true })).toBeVisible();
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
  await expect(page.getByText('Index up to date', { exact: true })).toBeVisible();
  const beforeHiding = requests;
  expect(beforeHiding).toBeGreaterThan(0);

  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, value: true });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await page.clock.runFor(6000);
  expect(requests).toBe(beforeHiding);

  await page.evaluate(() => {
    Object.defineProperty(document, 'hidden', { configurable: true, value: false });
    document.dispatchEvent(new Event('visibilitychange'));
  });
  await expect.poll(() => requests).toBe(beforeHiding + 1);
  await page.goto('/');
  const afterLeaving = requests;
  await page.clock.runFor(6000);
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
        ? [{ entry: file, path: 'semantic/report.txt' }]
        : [{ entry: folder, path: 'keyword/Field notes' }]
    }));
  });

  await page.goto('/files/');
  const search = page.getByRole('searchbox', { name: 'Search files' });
  const toggle = page.getByRole('button', { name: 'Semantic search', exact: true });
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  await expect(toggle).toHaveAttribute('title', /Semantic search on/);
  await search.fill('orchard');
  await expect(page.getByText('semantic/report.txt', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'orchard', enabled: true });

  await toggle.click();
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await expect(toggle).toHaveAttribute('title', /Semantic search off/);
  await expect(page.getByText('keyword/Field notes', { exact: true })).toBeVisible();
  await expect(page.getByText('semantic/report.txt', { exact: true })).toHaveCount(0);
  await expect(search).toHaveValue('orchard');
  expect(requests.at(-1)).toEqual({ query: 'orchard', enabled: false });

  await toggle.focus();
  await toggle.press('Space');
  await expect(toggle).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByText('semantic/report.txt', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'orchard', enabled: true });

  await toggle.press('Enter');
  await expect(page.getByText('keyword/Field notes', { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Clear search' }).click();
  await expect(search).toHaveValue('');
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await search.fill('updated');
  await expect(page.getByText('keyword/Field notes', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'updated', enabled: false });

  await page.getByRole('button', { name: 'Field notes', exact: true }).click();
  await page.getByRole('complementary', { name: 'Field notes', exact: true })
    .getByRole('button', { name: 'Open folder', exact: true }).click();
  await expect(page.getByRole('heading', { name: 'Field notes' })).toBeVisible();
  await expect(toggle).toHaveAttribute('aria-pressed', 'false');
  await expect(search).toHaveValue('');
  await search.fill('updated');
  await expect(page.getByText('keyword/Field notes', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'updated', enabled: false });

  await page.setViewportSize({ width: 390, height: 844 });
  await expect(toggle).toBeInViewport();
  await expect(search).toBeInViewport();
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
  await toggle.click();
  await expect(page.getByText('semantic/report.txt', { exact: true })).toBeVisible();
  expect(requests.at(-1)).toEqual({ query: 'updated', enabled: true });

  await page.reload();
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
  await expect(page.getByText('stale-semantic/report.txt')).toHaveCount(0);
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
  await expect(page.getByText('old/report.txt')).toHaveCount(0);
  await page.getByRole('button', { name: 'Clear search' }).click();
  await expect(page.getByRole('heading', { name: 'My files' })).toBeVisible();
  await expect(search).toBeFocused();
  await expect(search).toHaveValue('');
});
