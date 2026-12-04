import { create, fromBinary, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { expect, test, type Page } from '@playwright/test';
import {
  EntryKind, GetEntryRequestSchema, GetEntryResponseSchema, ListEntriesResponseSchema,
  ListChangesResponseSchema, ListWorkspacesRequestSchema, ListWorkspacesResponseSchema,
  UnlockWorkspaceRequestSchema, UnlockWorkspaceResponseSchema, LockWorkspaceResponseSchema
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import { GetIndexingStatusResponseSchema } from '../src/lib/gen/arcdos/search/v1/search_pb';

test.use({ locale: 'en-GB' });

const password = 'synthetic-preset-password';
const token = '1'.repeat(64);
const privateId = '93e8b123-719f-4590-b735-348ff4493a2f';
const privateText = 'Synthetic secure text';
const publicSpace = { workspaceId: 'primary', name: 'My files', defaultWorkspace: true, storageId: 'disk-one', capacityAvailable: true, totalBytes: 494_400_000_000n, usedBytes: 353_300_000_000n };
const archiveSpace = { workspaceId: 'archive', name: 'Archive drive', storageId: 'disk-two', capacityAvailable: true, totalBytes: 2_000_000_000_000n, usedBytes: 1_000_000_000_000n };
const privateSpace = { workspaceId: privateId, name: 'Secret records', secure: true, storageId: 'disk-three', capacityAvailable: true, totalBytes: 1_000_000_000_000n, usedBytes: 100_000_000_000n };
const root = { entryId: 'root', revision: 'r1', kind: EntryKind.DIRECTORY };
const privateFile = { entryId: 'private-file-id', parentId: 'root', revision: 'r1', name: 'vault-note.txt', kind: EntryKind.FILE, sizeBytes: BigInt(Buffer.byteLength(privateText)) };
const publicFile = { entryId: 'public-file-id', parentId: 'root', revision: 'r1', name: 'public-note.txt', kind: EntryKind.FILE, sizeBytes: 3n };
const wire = <D extends DescMessage>(schema: D, data?: MessageInitShape<D>) => ({
  contentType: 'application/proto', body: Buffer.from(toBinary(schema, create(schema, data)))
});

async function fixture(page: Page) {
  let unlocked = false;
  let omitPrivate = false;
  const privateHeaders: Record<string, string>[] = [];
  await page.route('**/auth/session', route => route.fulfill({ json: { mode: 'disabled', files_enabled: true } }));
  await page.route('**/arcdos.files.v1.WorkspaceService/ListWorkspaces', route => {
    const request = fromBinary(ListWorkspacesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    return route.fulfill(wire(ListWorkspacesResponseSchema, {
      workspaces: unlocked && request.secureSessionToken === token && !omitPrivate ? [publicSpace, archiveSpace, privateSpace] : [publicSpace, archiveSpace],
      secureWorkspaceEnabled: true
    }));
  });
  await page.route('**/arcdos.files.v1.WorkspaceService/UnlockWorkspace', route => {
    const request = fromBinary(UnlockWorkspaceRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    if (request.password !== password) return route.fulfill({ status: 403, json: { code: 'permission_denied', message: 'Incorrect workspace password' } });
    unlocked = true;
    return route.fulfill(wire(UnlockWorkspaceResponseSchema, { workspace: privateSpace, sessionToken: token, expiresInSeconds: 900 }));
  });
  await page.route('**/arcdos.files.v1.WorkspaceService/LockWorkspace', route => {
    unlocked = false;
    return route.fulfill(wire(LockWorkspaceResponseSchema));
  });
  await page.route(/\/arcdos\.(files|search)\.v1\.(FileService|SearchService)\/[A-Za-z]+$/, async route => {
    const url = new URL(route.request().url());
    const secret = url.pathname.includes(`/_workspaces/${privateId}/`);
    if (secret) {
      const headers = await route.request().allHeaders();
      privateHeaders.push(headers);
      if (!unlocked || headers['x-arcdos-workspace-token'] !== token) {
        return route.fulfill({ status: 401, json: { code: 'unauthenticated', message: 'Secure workspace is locked' } });
      }
    }
    switch (url.pathname.split('/').at(-1)) {
      case 'GetEntry': {
        const request = fromBinary(GetEntryRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
        return route.fulfill(wire(GetEntryResponseSchema, { entry: request.entryId === privateFile.entryId ? privateFile : root }));
      }
      case 'ListEntries': return route.fulfill(wire(ListEntriesResponseSchema, { entries: [secret ? privateFile : publicFile], totalEntries: 1n }));
      case 'ListChanges': return route.fulfill(wire(ListChangesResponseSchema));
      case 'GetIndexingStatus': return route.fulfill(wire(GetIndexingStatusResponseSchema));
      default: return route.fulfill({ status: 501, json: { code: 'unimplemented' } });
    }
  });
  await page.route('**/api/files/v1/private-file-id/content', async route => {
    const headers = await route.request().allHeaders();
    privateHeaders.push(headers);
    expect(new URL(route.request().url()).pathname).toContain(`/_workspaces/${privateId}/`);
    expect(headers['x-arcdos-workspace-token']).toBe(token);
    await route.fulfill({ contentType: 'text/plain', body: privateText });
  });
  return { privateHeaders, omitPrivate: () => { omitPrivate = true; } };
}

async function unlock(page: Page) {
  await page.getByRole('button', { name: 'Unlock secure workspace', exact: true }).click();
  await page.getByLabel('Workspace password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Unlock', exact: true }).click();
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toBeVisible();
}

test('shows separate disk usage and reveals private metadata only after password unlock', async ({ page }) => {
  const state = await fixture(page);
  await page.goto('/files/');
  await expect(page.getByLabel('Disk usage', { exact: true })).toContainText(/353[.,]3 GB of 494[.,]4 GB used/);
  await expect(page.getByRole('progressbar', { name: /disk usage$/ })).toHaveCount(2);
  await expect(page.getByText('Secret records', { exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toHaveCount(0);
  await page.getByRole('button', { name: 'Unlock secure workspace', exact: true }).click();
  await page.getByLabel('Workspace password', { exact: true }).fill('incorrect');
  await page.getByRole('button', { name: 'Unlock', exact: true }).click();
  await expect(page.getByRole('alert')).toHaveText('Incorrect workspace password');
  await page.getByLabel('Workspace password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Unlock', exact: true }).click();
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toBeVisible();
  await expect(page.getByRole('progressbar', { name: /disk usage$/ })).toHaveCount(3);
  await expect(page).toHaveURL(new RegExp(`workspace=${privateId}`));
  await page.getByRole('button', { name: 'vault-note.txt', exact: true }).click();
  await expect(page.getByText(privateText, { exact: true })).toBeVisible();
  await page.getByRole('button', { name: 'Favorite vault-note.txt', exact: true }).click();
  const storage = await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }));
  expect(storage).not.toContain(password);
  expect(storage).not.toContain(token);
  expect(storage).not.toContain(privateFile.entryId);
  expect(page.url()).not.toContain(token);
  await page.getByRole('button', { name: 'Lock secure workspace', exact: true }).click();
  await expect(page.getByRole('button', { name: 'public-note.txt', exact: true })).toBeVisible();
  await expect(page.getByText(privateText, { exact: true })).toHaveCount(0);
  await expect(page.getByText('Secret records', { exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toHaveCount(0);
  await expect(page.getByRole('progressbar', { name: /disk usage$/ })).toHaveCount(2);
  expect(state.privateHeaders.length).toBeGreaterThan(0);
  expect(state.privateHeaders.every(headers => headers['x-arcdos-workspace-token'] === token)).toBe(true);
  await page.reload();
  await expect(page.getByRole('button', { name: 'Unlock secure workspace', exact: true })).toBeVisible();
  await expect(page.getByText('Secret records', { exact: true })).toHaveCount(0);
});

test('clears private files when refreshed discovery no longer grants the secure workspace', async ({ page }) => {
  await page.clock.install();
  const state = await fixture(page);
  await page.goto('/files/');
  await unlock(page);
  state.omitPrivate();
  await page.clock.fastForward(31_000);
  await expect(page.getByRole('button', { name: 'public-note.txt', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'Unlock secure workspace', exact: true })).toBeVisible();
});

test('requires a new password after reloading an unlocked workspace link', async ({ page }) => {
  const state = await fixture(page);
  await page.goto('/files/');
  await unlock(page);
  const previous = state.privateHeaders.length;
  await page.reload();
  await expect(page.getByRole('dialog', { name: 'Unlock secure workspace' })).toBeVisible();
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toHaveCount(0);
  await expect(page.getByText('Secret records', { exact: true })).toHaveCount(0);
  expect(state.privateHeaders.length).toBe(previous);
});
