import { create, fromBinary, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { expect, test, type Page } from '@playwright/test';
import {
  BeginUploadRequestSchema, BeginUploadResponseSchema, CommitUploadRequestSchema, CommitUploadResponseSchema,
  EntryKind, EntrySchema, GetEntryResponseSchema, ListChangesResponseSchema, ListEntriesResponseSchema, UploadSchema,
  type Entry
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import { GetIndexingStatusResponseSchema } from '../src/lib/gen/arcdos/search/v1/search_pb';
import { mockStorageDiscovery } from './storage-fixture';

test.beforeEach(({ page }) => mockStorageDiscovery(page));

const sessionCookie = 'arcdos_fixture_session=synthetic-session';
const fileName = 'uploaded.txt';
const login = 'Sign in with Cloudflare Access';

const wire = <Descriptor extends DescMessage>(schema: Descriptor, data?: MessageInitShape<Descriptor>) => ({
  contentType: 'application/proto',
  body: Buffer.from(toBinary(schema, create(schema, data)))
});

async function mockSignedIn(page: Page, baseURL: string, mode: 'cloudflare' | 'disabled' | 'oidc' = 'cloudflare') {
  let authenticated = true;
  let uploaded = false;
  let bulkRevoked = false;
  const calls: { operation: string; headers: Record<string, string> }[] = [];
  const root = create(EntrySchema, { entryId: 'root', revision: 'root-revision', kind: EntryKind.DIRECTORY });
  const file = create(EntrySchema, {
    entryId: 'fixture-file', parentId: root.entryId, name: fileName,
    revision: 'file-revision', kind: EntryKind.FILE, sizeBytes: 3n
  });

  await page.context().addCookies([{
    name: 'arcdos_fixture_session', value: 'synthetic-session', url: baseURL, httpOnly: true, sameSite: 'Lax'
  }]);
  await page.route('**/auth/session', (route) => route.fulfill({
    json: mode === 'disabled' ? { mode, files_enabled: true } : authenticated
      ? { mode, user: { name: 'Test Member', roles: ['member'] }, ...(mode === 'oidc' ? { csrf_token: 'fixture-csrf' } : {}) }
      : { mode }
  }));
  await page.route('**/auth/logout', async (route) => {
    calls.push({ operation: route.request().method() + ' logout', headers: await route.request().allHeaders() });
    authenticated = false;
    await route.fulfill({ status: 204 });
  });
  await page.route('**/cdn-cgi/access/logout', async (route) => {
    authenticated = false;
    await route.fulfill({ body: '<!doctype html><title>Signed out of Access</title>', contentType: 'text/html' });
  });
  await page.route('**/arcdos.search.v1.SearchService/GetIndexingStatus', (route) => route.fulfill(
    authenticated ? wire(GetIndexingStatusResponseSchema) : {
      status: 401, json: { code: 'unauthenticated', message: 'Expired test session' }
    }
  ));
  await page.route(/\/arcdos\.files\.v1\.(FileService|TransferService)\/[A-Za-z]+$/, async (route) => {
    const procedure = new URL(route.request().url()).pathname.split('/').at(-1);
    calls.push({ operation: route.request().method() + ' ' + procedure, headers: await route.request().allHeaders() });
    if (!authenticated) {
      await route.fulfill({ status: 401, json: { code: 'unauthenticated', message: 'Expired test session' } });
      return;
    }
    switch (procedure) {
      case 'GetEntry':
        await route.fulfill(wire(GetEntryResponseSchema, { entry: root }));
        break;
      case 'ListEntries':
        await route.fulfill(wire(ListEntriesResponseSchema, { entries: uploaded ? [file] : [] }));
        break;
      case 'ListChanges':
        await route.fulfill(wire(ListChangesResponseSchema));
        break;
      case 'BeginUpload':
        await route.fulfill(wire(BeginUploadResponseSchema, {
          upload: create(UploadSchema, { uploadId: 'fixture-upload', sizeBytes: 3n })
        }));
        break;
      case 'CommitUpload':
        uploaded = true;
        await route.fulfill(wire(CommitUploadResponseSchema, { entry: file }));
        break;
      default:
        await route.fulfill({ status: 501, json: { code: 'unimplemented' } });
    }
  });
  await page.route('**/api/files/v1/uploads/fixture-upload', async (route) => {
    calls.push({ operation: route.request().method() + ' upload', headers: await route.request().allHeaders() });
    await route.fulfill({ status: 204, headers: { 'Upload-Offset': '3' } });
  });
  await page.route('**/api/files/v1/fixture-file/content', async (route) => {
    calls.push({ operation: route.request().method() + ' content', headers: await route.request().allHeaders() });
    await route.fulfill(bulkRevoked
      ? { status: 401 }
      : { body: 'abc', contentType: 'application/octet-stream' });
  });
  return {
    calls, revokeSession: () => { authenticated = false; },
    revokeBulk: () => { bulkRevoked = true; }
  };
}

test('uploads up to three files concurrently and expands transfer details on demand', async ({ page, baseURL }) => {
  await mockSignedIn(page, baseURL!, 'disabled');
  const stages = new Map<string, { name: string; sizeBytes: bigint }>();
  const entries: Entry[] = [];
  let revision = 0;
  const chunks: string[] = [];
  const { promise: held, resolve: release } = Promise.withResolvers<void>();
  const { promise: firstHeld, resolve: releaseFirst } = Promise.withResolvers<void>();
  await page.route('**/arcdos.files.v1.FileService/GetEntry', route => route.fulfill(wire(GetEntryResponseSchema, {
    entry: create(EntrySchema, { entryId: 'root', kind: EntryKind.DIRECTORY, revision: String(revision) })
  })));
  await page.route('**/arcdos.files.v1.FileService/ListEntries', route =>
    route.fulfill(wire(ListEntriesResponseSchema, { entries })));
  await page.route('**/arcdos.files.v1.TransferService/BeginUpload', async (route) => {
    const request = fromBinary(BeginUploadRequestSchema, route.request().postDataBuffer()!);
    expect(request.expectedParentRevision).toBe(String(revision));
    stages.set(request.name, request);
    await route.fulfill(wire(BeginUploadResponseSchema, {
      upload: create(UploadSchema, { uploadId: request.name, sizeBytes: request.sizeBytes })
    }));
  });
  await page.route('**/arcdos.files.v1.TransferService/CommitUpload', async (route) => {
    const request = fromBinary(CommitUploadRequestSchema, route.request().postDataBuffer()!);
    expect(request.expectedParentRevision).toBe(String(revision));
    revision += 1;
    const { name, sizeBytes } = stages.get(request.uploadId)!;
    const entry = create(EntrySchema, {
      name, sizeBytes, entryId: request.uploadId, parentId: 'root', kind: EntryKind.FILE, revision: 'file-revision'
    });
    entries.push(entry);
    await route.fulfill(wire(CommitUploadResponseSchema, { entry }));
  });
  await page.route('**/api/files/v1/uploads/*', async (route) => {
    const name = new URL(route.request().url()).pathname.split('/').at(-1)!;
    chunks.push(name);
    await (name === 'alpha.txt' ? firstHeld : held);
    await route.fulfill({ status: 204, headers: { 'Upload-Offset': '3' } });
  });

  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  const names = ['alpha.txt', 'bravo.txt', 'charlie.txt', 'delta.txt'];
  try {
    await page.locator('input[type="file"]').setInputFiles(names.map(name => ({
      name, mimeType: 'text/plain', buffer: Buffer.from('abc')
    })));
    await expect.poll(() => [...chunks].sort()).toEqual(names.slice(0, 3));
    const header = page.locator('.drive-top');
    const toggle = header.getByRole('button', { name: /^Transfers,/ });
    await expect(header.getByRole('button', { name: /^Appearance:/ })).toBeVisible();
    await expect(toggle).toHaveText('0/4');
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    await expect(page.getByText('Queued', { exact: true })).toBeHidden();
    await toggle.click();
    await expect(toggle).toHaveAttribute('aria-expanded', 'true');
    await expect(page.getByText('Uploading', { exact: true })).toHaveCount(3);
    await expect(page.getByText('Queued', { exact: true })).toBeVisible();
    await toggle.press('Escape');
    await expect(toggle).toHaveAttribute('aria-expanded', 'false');
    releaseFirst();
    await expect(toggle).toHaveText('1/4');
  } finally {
    releaseFirst();
    release();
  }
  await expect(page.getByRole('button', { name: 'Transfers, 4 of 4 complete' })).toHaveText('4/4');
  for (const name of names) await expect(page.getByRole('button', { name, exact: true })).toBeVisible();

  const canvas = page.getByRole('region', { name: 'File entries' });
  await canvas.press('Shift+F10');
  await page.getByRole('menuitem', { name: 'Create file' }).click();
  const dialog = page.getByRole('dialog', { name: 'Create file' });
  await dialog.getByLabel('File name').fill('empty.txt');
  await dialog.getByRole('button', { name: 'Create file' }).click();
  await expect(page.getByRole('button', { name: 'empty.txt', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Transfers, 1 of 1 complete' })).toHaveText('1/1');
  expect(stages.get('empty.txt')?.sizeBytes).toBe(0n);
  expect(chunks).not.toContain('empty.txt');
});

test('opens creation actions only from the empty writable canvas', async ({ page, baseURL }) => {
  await mockSignedIn(page, baseURL!, 'disabled');
  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  await expect(page.getByRole('button', { name: 'New folder' })).toHaveCount(0);
  const canvas = page.getByRole('region', { name: 'File entries' });
  await canvas.click({ button: 'right', position: { x: 20, y: 80 } });
  const menu = page.getByRole('menu', { name: 'Folder actions' });
  await expect(menu.getByRole('menuitem', { name: 'Create file' })).toBeVisible();
  await menu.getByRole('menuitem', { name: 'New folder' }).click();
  const dialog = page.getByRole('dialog', { name: 'New folder' });
  await expect(dialog.getByLabel('Folder name')).toBeFocused();
  await dialog.getByRole('button', { name: 'Cancel' }).click();
  await page.getByRole('button', { name: 'Rubbish bin' }).click();
  await canvas.click({ button: 'right', position: { x: 20, y: 80 } });
  await expect(menu).toBeHidden();
});

test('starts Cloudflare sign-in with a full same-origin navigation', async ({ page }) => {
  await page.route('**/auth/session', (route) => route.fulfill({ json: { mode: 'cloudflare' } }));
  await page.goto('/files/');
  await expect(page.getByLabel('Development token')).toHaveCount(0);
  await page.route(/\/files\/\??$/, (route) => route.fulfill({
    body: '<!doctype html><title>Synthetic Access redirect</title>', contentType: 'text/html'
  }));
  const request = page.waitForRequest(/\/files\/\??$/);
  await page.getByRole('button', { name: login }).click();
  expect((await request).method()).toBe('GET');
  await expect(page).toHaveTitle('Synthetic Access redirect');
});

test('uses Access cookies and same-origin request headers and signs out through Access', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  const { calls } = await mockSignedIn(page, baseURL);
  await page.goto('/files/');
  await expect(page.getByText('Test Member', { exact: true })).toBeVisible();
  await expect(page.getByText('Cloudflare Access', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  await page.locator('input[type="file"]').setInputFiles({
    name: fileName, mimeType: 'text/plain', buffer: Buffer.from('abc')
  });
  await page.getByRole('button', { name: fileName, exact: true }).click();
  const preview = page.getByRole('complementary', { name: fileName });
  await expect(preview.getByLabel('File contents')).toHaveText('abc');
  await preview.getByRole('button', { name: 'Close preview' }).click();
  await page.getByRole('button', { name: 'Sign out', exact: true }).click();
  await expect(page).toHaveTitle('Signed out of Access');
  expect(await page.evaluate(() => {
    return [localStorage, sessionStorage].every((storage) => !JSON.stringify(storage).includes('synthetic-session'));
  })).toBe(true);
  for (const operation of ['POST ListEntries', 'POST BeginUpload', 'PATCH upload', 'POST CommitUpload']) {
    const request = calls.find((call) => call.operation === operation);
    expect(request?.headers['x-arcdos-request'], operation).toBe('1');
    expect(request?.headers['x-csrf-token'], operation).toBeUndefined();
    expect(request?.headers.cookie, operation).toContain(sessionCookie);
    expect(request?.headers.authorization, operation).toBeUndefined();
  }
  const content = calls.find((call) => call.operation === 'GET content');
  expect(content?.headers.cookie).toContain(sessionCookie);
  expect(content?.headers['x-csrf-token']).toBeUndefined();
  expect(content?.headers.authorization).toBeUndefined();
});

test('clears the workspace after a rejected Connect session', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  const { revokeSession } = await mockSignedIn(page, baseURL);
  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  revokeSession();
  await page.getByRole('button', { name: 'Refresh', exact: true }).click();
  await expect(page.getByRole('alert')).toHaveText('Your session ended. Sign in to continue.');
  await expect(page.getByRole('button', { name: login })).toBeVisible();
  await expect(page.getByRole('navigation', { name: 'Workspace' })).toHaveCount(0);
});

test('clears the workspace after a rejected bulk session', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  const { revokeBulk } = await mockSignedIn(page, baseURL);
  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  await page.locator('input[type="file"]').setInputFiles({
    name: fileName, mimeType: 'text/plain', buffer: Buffer.from('abc')
  });
  revokeBulk();
  await page.getByRole('button', { name: fileName, exact: true }).click();
  await expect(page.getByRole('button', { name: login })).toBeVisible();
  await expect(page.getByRole('complementary', { name: fileName })).toHaveCount(0);
});

test('keeps development access behind an explicit server mode', async ({ page }) => {
  await page.route('**/auth/session', (route) => route.fulfill({ status: 503 }));
  await page.goto('/files/');
  await expect(page.getByRole('alert')).toHaveText('Could not check your session. Try again.');
  await expect(page.getByLabel('Development token')).toHaveCount(0);
  await page.route('**/auth/session', (route) => route.fulfill({ json: { mode: 'development' } }));
  await page.getByRole('button', { name: 'Check session again' }).click();
  await expect(page.getByLabel('Development token')).toBeVisible();
  await expect(page.getByRole('button', { name: login })).toHaveCount(0);
});

test('opens the actual workspace directly when authentication is disabled', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  await mockSignedIn(page, baseURL, 'disabled');
  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  await expect(page.getByText('Authentication disabled', { exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: login })).toHaveCount(0);
  await expect(page.getByLabel('Development token')).toHaveCount(0);
  await expect(page.getByText('Authentik')).toHaveCount(0);
});

test('keeps the workspace closed when the file API itself is disabled', async ({ page }) => {
  await page.route('**/auth/session', (route) => route.fulfill({ json: { mode: 'disabled' } }));
  await page.goto('/files/');
  await expect(page.getByText('The server has file access disabled.')).toBeVisible();
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toHaveCount(0);
});


test('starts Keycloak sign-in via the server login route', async ({ page }) => {
  await page.route('**/auth/session', (route) => route.fulfill({ json: { mode: 'oidc' } }));
  await page.route(/\/auth\/login\??$/, (route) => route.fulfill({
    body: '<!doctype html><title>Synthetic Keycloak redirect</title>', contentType: 'text/html'
  }));
  await page.goto('/files/');
  const request = page.waitForRequest(/\/auth\/login\??$/);
  await page.getByRole('button', { name: 'Sign in with Keycloak' }).click();
  expect((await request).method()).toBe('GET');
  await expect(page).toHaveTitle('Synthetic Keycloak redirect');
});

test('draws sign-in currents around the pointer and honors reduced motion', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.route('**/auth/session', (route) => route.fulfill({ json: { mode: 'oidc' } }));
  await page.goto('/files/');
  await expect(page.getByRole('button', { name: 'Sign in with Keycloak' })).toBeVisible();
  await expect(page.getByRole('region', { name: 'Connect to your files' })).toHaveCSS('backdrop-filter', /blur/);
  const canvas = page.locator('.drive-gate-lights canvas');
  const tile = page.locator('.brand-mark svg');
  const runningShimmers = () => tile.evaluate((element) => element.getAnimations({ subtree: true })
    .filter((animation) => animation.playState === 'running').length);
  await expect(canvas).toBeVisible();
  await expect(tile).toBeVisible();
  await expect.poll(runningShimmers).toBeGreaterThan(0);
  const readFrame = () => canvas.evaluate((element: HTMLCanvasElement) => element.toDataURL());
  const initial = await readFrame();
  await expect.poll(readFrame).not.toBe(initial);

  const pointer = { x: 150, y: 145 };
  const nearbyPixels = () => canvas.evaluate((element: HTMLCanvasElement, { x, y }) => {
    const scale = element.width / element.clientWidth;
    const size = Math.round(68 * scale);
    const pixels = element.getContext('2d')!.getImageData(
      Math.round((x - 34) * scale), Math.round((y - 34) * scale), size, size
    ).data;
    let visible = 0;
    for (let index = 3; index < pixels.length; index += 4) {
      if (pixels[index] > 45) visible += 1;
    }
    return visible;
  }, pointer);
  await expect.poll(nearbyPixels).toBeGreaterThan(8);
  const beforePointer = await readFrame();
  await page.mouse.move(pointer.x, pointer.y);
  await expect.poll(readFrame).not.toBe(beforePointer);
  await expect.poll(nearbyPixels).toBeGreaterThan(8);

  await page.emulateMedia({ reducedMotion: 'reduce' });
  await expect.poll(runningShimmers).toBe(0);
  await page.evaluate(() => new Promise((resolve) => requestAnimationFrame(() => requestAnimationFrame(resolve))));
  const stillFrame = await readFrame();
  await page.evaluate(() => new Promise((resolve) => setTimeout(resolve, 100)));
  expect(await readFrame()).toBe(stillFrame);
  await page.emulateMedia({ reducedMotion: 'no-preference' });
  await expect.poll(readFrame).not.toBe(stillFrame);
  await expect.poll(runningShimmers).toBeGreaterThan(0);
  expect((await page.request.get('/arcdos.svg')).ok()).toBe(true);
});

test('sends CSRF headers for Keycloak uploads and sign-out', async ({ page, baseURL }) => {
  if (!baseURL) throw new Error('The Playwright base URL is required.');
  const { calls } = await mockSignedIn(page, baseURL, 'oidc');
  await page.goto('/files/');
  await expect(page.getByText('Test Member', { exact: true })).toBeVisible();
  await expect(page.getByText('Keycloak', { exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
  await page.locator('input[type="file"]').setInputFiles({
    name: fileName, mimeType: 'text/plain', buffer: Buffer.from('abc')
  });
  await expect(page.getByRole('button', { name: fileName, exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Sign out', exact: true }).filter({ visible: true }).click();
  await expect(page.getByRole('button', { name: 'Sign in with Keycloak' })).toBeVisible();
  for (const operation of ['POST BeginUpload', 'PATCH upload', 'POST CommitUpload', 'POST logout']) {
    const request = calls.find((call) => call.operation === operation);
    expect(request?.headers['x-csrf-token']).toBe('fixture-csrf');
    expect(request?.headers.cookie).toContain(sessionCookie);
  }
});

test.describe('Android web app transfers', () => {
  test.use({ viewport: { width: 390, height: 844 }, isMobile: true, hasTouch: true });

  test('uploads and downloads the original bytes with a Keycloak session', async ({ page, baseURL }) => {
    if (!baseURL) throw new Error('The Playwright base URL is required.');
    const { calls } = await mockSignedIn(page, baseURL, 'oidc');
    await page.goto('/files');
    await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
    const chooserEvent = page.waitForEvent('filechooser');
    await page.getByRole('button', { name: 'Upload', exact: true }).tap();
    const uploadRequest = page.waitForRequest(request => request.method() === 'PATCH'
      && new URL(request.url()).pathname === '/api/files/v1/uploads/fixture-upload');
    await (await chooserEvent).setFiles({ name: fileName, mimeType: 'text/plain', buffer: Buffer.from('abc') });
    await expect(page.getByRole('button', { name: fileName, exact: true })).toBeVisible();
    expect((await uploadRequest).postDataBuffer()).toEqual(Buffer.from('abc'));
    await page.getByRole('button', { name: fileName, exact: true }).tap();
    await expect(page.getByLabel('File contents')).toHaveText('abc');
    await page.getByRole('button', { name: 'Show details', exact: true }).tap();
    const downloadEvent = page.waitForEvent('download');
    await page.getByRole('button', { name: 'Download', exact: true }).tap();
    const download = await downloadEvent;
    expect(download.suggestedFilename()).toBe(fileName);
    const stream = await download.createReadStream();
    const chunks: Buffer[] = [];
    for await (const chunk of stream) chunks.push(Buffer.from(chunk));
    expect(Buffer.concat(chunks).toString()).toBe('abc');
    expect(await download.failure()).toBeNull();
    for (const operation of ['POST BeginUpload', 'PATCH upload', 'POST CommitUpload']) {
      const request = calls.find(call => call.operation === operation);
      expect(request?.headers['x-csrf-token']).toBe('fixture-csrf');
      expect(request?.headers.cookie).toContain(sessionCookie);
    }
    expect(calls.find(call => call.operation === 'GET content')?.headers.cookie).toContain(sessionCookie);
  });
});
