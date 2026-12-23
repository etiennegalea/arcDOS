import { create, fromBinary, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { expect, test, type Page, type Route } from '@playwright/test';
import { CheckResponseSchema } from '../src/lib/gen/arcdos/account/v1/health_pb';
import {
  ChangeVaultPasswordRequestSchema, ChangeVaultPasswordResponseSchema, EntryKind,
  GetEntryRequestSchema, GetEntryResponseSchema, ListEntriesRequestSchema, ListEntriesResponseSchema,
  ListChangesResponseSchema, ListWorkspacesResponseSchema, SetEntriesHiddenRequestSchema, SetEntriesHiddenResponseSchema,
  UnlockWorkspaceRequestSchema, UnlockWorkspaceResponseSchema, LockWorkspaceResponseSchema
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import { GetIndexingStatusResponseSchema, ListVectorFilesResponseSchema } from '../src/lib/gen/arcdos/search/v1/search_pb';

test.use({ locale: 'en-GB' });

const password = 'synthetic-preset-password';
const vaultCookieName = '__Host-arcdos-vault';
const vaultCookieValue = '1'.repeat(64);
const vaultCookie = `${vaultCookieName}=${vaultCookieValue}`;
const cookieAttributes = 'Path=/; HttpOnly; Secure; SameSite=Strict';
const expiredCookie = `${vaultCookieName}=; Max-Age=0; ${cookieAttributes}`;
const privateText = 'Synthetic secure text';
const publicSpace = { workspaceId: 'primary', name: 'My files', defaultWorkspace: true, storageId: 'disk-one', capacityAvailable: true, totalBytes: 494_400_000_000n, usedBytes: 353_300_000_000n };
const archiveSpace = { workspaceId: 'archive', name: 'Archive drive', storageId: 'disk-two', capacityAvailable: true, totalBytes: 2_000_000_000_000n, usedBytes: 1_000_000_000_000n };
const root = { entryId: 'root', revision: 'r1', kind: EntryKind.DIRECTORY };
const privateFile = { entryId: 'private-file-id', parentId: 'root', revision: 'r1', name: 'vault-note.txt', kind: EntryKind.FILE, sizeBytes: BigInt(Buffer.byteLength(privateText)) };
const publicFile = { entryId: 'public-file-id', parentId: 'root', revision: 'r1', name: 'public-note.txt', kind: EntryKind.FILE, sizeBytes: 3n };
const folder = { entryId: 'folder-id', parentId: 'root', revision: 'r1', name: 'Reports', kind: EntryKind.DIRECTORY };
const child = { entryId: 'child-id', parentId: folder.entryId, revision: 'r1', name: 'report.txt', kind: EntryKind.FILE, sizeBytes: 3n };
const wire = <D extends DescMessage>(schema: D, data?: MessageInitShape<D>) => ({
  contentType: 'application/proto', body: Buffer.from(toBinary(schema, create(schema, data)))
});
const vaultButton = (page: Page) => page.getByRole('button', { name: 'Vault', exact: true });

async function fixture(page: Page, mode: 'disabled' | 'cloudflare' = 'disabled') {
  const context = page.context();
  let unlocked = false;
  let signedIn = true;
  const entries = [privateFile, publicFile, folder, child];
  const hidden = new Set([privateFile.entryId]);
  let contentRequests = 0;
  let unlockRequests = 0;
  let lockRequests = 0;
  let rejectLock = false;
  function isHidden(entry: typeof entries[number]) {
    return hidden.has(entry.entryId) || hidden.has(entry.parentId);
  }
  async function canSeeHidden(route: Route) {
    const headers = await route.request().allHeaders();
    expect(headers['x-arcdos-workspace-token']).toBeUndefined();
    return unlocked && Boolean(headers.cookie?.split(';').some((cookie) => cookie.trim() === vaultCookie));
  }
  const unauthorized = { status: 401, json: { code: 'unauthenticated', message: 'Sign-in required' } };
  await context.route('**/auth/session', route => route.fulfill({ json: mode === 'disabled'
    ? { mode, files_enabled: true } : signedIn ? { mode, user: { name: 'Test Member', roles: ['member'] } } : { mode } }));
  await context.route('**/cdn-cgi/access/logout', route => {
    expect(unlocked).toBe(false);
    signedIn = false;
    return route.fulfill({ body: '<!doctype html><title>Signed out of Access</title>', contentType: 'text/html' });
  });
  await context.route('**/arcdos.files.v1.WorkspaceService/ListWorkspaces', async route => signedIn
    ? route.fulfill(wire(ListWorkspacesResponseSchema, {
      workspaces: [publicSpace, archiveSpace], secureWorkspaceEnabled: true, vaultUnlocked: await canSeeHidden(route)
    })) : route.fulfill(unauthorized));
  await context.route('**/arcdos.files.v1.WorkspaceService/UnlockWorkspace', route => {
    const request = fromBinary(UnlockWorkspaceRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    expect(request.browserSession).toBe(true);
    if (request.password !== password) return route.fulfill({ status: 403, json: { code: 'permission_denied', message: 'Incorrect vault password' } });
    unlockRequests += 1;
    unlocked = true;
    return route.fulfill({ ...wire(UnlockWorkspaceResponseSchema), headers: { 'set-cookie': `${vaultCookie}; ${cookieAttributes}` } });
  });
  await context.route('**/arcdos.files.v1.WorkspaceService/LockWorkspace', async route => {
    lockRequests += 1;
    if (rejectLock) return route.fulfill({ status: 503, json: { code: 'unavailable', message: 'Busy' } });
    if (await canSeeHidden(route)) unlocked = false;
    return route.fulfill({ ...wire(LockWorkspaceResponseSchema), headers: { 'set-cookie': expiredCookie } });
  });
  await context.route(/\/arcdos\.(files|search)\.v1\.(FileService|SearchService)\/[A-Za-z]+$/, async route => {
    const url = new URL(route.request().url());
    if (!signedIn) return route.fulfill(unauthorized);
    const vaultVisible = await canSeeHidden(route);
    const available = (entry: typeof entries[number]) => vaultVisible || !isHidden(entry);
    switch (url.pathname.split('/').at(-1)) {
      case 'GetEntry': {
        const request = fromBinary(GetEntryRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
        if ((!request.entryId && !request.path.length) || request.entryId === root.entryId) {
          return route.fulfill(wire(GetEntryResponseSchema, { entry: root }));
        }
        const entry = entries.find((entry) => entry.entryId === request.entryId || entry.name === request.path.at(-1));
        if (!entry || !available(entry)) return route.fulfill({ status: 404, json: { code: 'not_found', message: 'Entry not found' } });
        return route.fulfill(wire(GetEntryResponseSchema, { entry: { ...entry, hidden: isHidden(entry) } }));
      }
      case 'ListEntries': {
        const { parentId } = fromBinary(ListEntriesRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
        const visible = entries.filter((entry) => entry.parentId === (parentId || root.entryId) && available(entry));
        return route.fulfill(wire(ListEntriesResponseSchema, {
          entries: visible.map((entry) => ({ ...entry, hidden: isHidden(entry) })), totalEntries: BigInt(visible.length)
        }));
      }
      case 'SetEntriesHidden': {
        if (!vaultVisible) return route.fulfill({ status: 401, json: { code: 'unauthenticated', message: 'Vault is locked' } });
        const request = fromBinary(SetEntriesHiddenRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
        for (const id of request.entryIds) {
          if (request.hidden) hidden.add(id);
          else hidden.delete(id);
        }
        return route.fulfill(wire(SetEntriesHiddenResponseSchema));
      }
      case 'ListChanges': return route.fulfill(wire(ListChangesResponseSchema));
      case 'GetIndexingStatus': return route.fulfill(wire(GetIndexingStatusResponseSchema));
      case 'ListVectorFiles': return route.fulfill(wire(ListVectorFilesResponseSchema, {
        files: entries.filter((entry) => entry.kind === EntryKind.FILE && available(entry)).map((entry) => ({
          entry: { ...entry, hidden: isHidden(entry) }, path: entry.name
        }))
      }));
      default: return route.fulfill({ status: 501, json: { code: 'unimplemented' } });
    }
  });
  await context.route('**/api/files/v1/private-file-id/content', async route => {
    expect(new URL(route.request().url()).pathname).toBe('/api/files/v1/private-file-id/content');
    if (!signedIn || !await canSeeHidden(route)) return route.fulfill({ status: 404 });
    contentRequests += 1;
    await route.fulfill({ contentType: 'text/plain', body: privateText });
  });
  return {
    contentRequests: () => contentRequests,
    unlockRequests: () => unlockRequests,
    lockRequests: () => lockRequests,
    revoke: () => { unlocked = false; },
    signIn: () => { signedIn = true; },
    rejectLock: () => { rejectLock = true; }
  };
}

async function unlock(page: Page) {
  await vaultButton(page).click();
  await page.getByLabel('Vault password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Unlock', exact: true }).click();
  await expect(vaultButton(page)).toHaveAttribute('aria-pressed', 'true');
}

test('accepts eight lowercase letters as a new vault password', async ({ page }) => {
  await fixture(page);
  const replacement = 'testnext';
  await page.route('**/arcdos.files.v1.WorkspaceService/ChangeVaultPassword', route => {
    const request = fromBinary(ChangeVaultPasswordRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
    expect(request.currentPassword).toBe(password);
    expect(request.newPassword).toBe(replacement);
    return route.fulfill(wire(ChangeVaultPasswordResponseSchema));
  });
  await page.goto('/files/');
  await expect(vaultButton(page)).toBeVisible();
  await page.getByRole('button', { name: 'Settings', exact: true }).click();
  const settings = page.getByRole('dialog', { name: 'Settings' });
  const general = settings.getByRole('tab', { name: 'General', exact: true });
  const privacy = settings.getByRole('tab', { name: 'Privacy', exact: true });
  await expect(general).toHaveAttribute('aria-selected', 'true');
  await expect(settings.getByLabel('Current password', { exact: true })).toBeHidden();
  await general.press('ArrowRight');
  await expect(privacy).toBeFocused();
  await expect(settings.getByRole('tabpanel', { name: 'Privacy', exact: true })).toBeVisible();
  await expect(settings.getByRole('switch')).toHaveCount(0);
  await settings.getByLabel('Current password', { exact: true }).fill(password);
  await settings.getByLabel('New password', { exact: true }).fill(replacement);
  await settings.getByLabel('Repeat new password', { exact: true }).fill(replacement);
  await settings.getByRole('button', { name: 'Change vault password' }).click();
  await expect(settings.getByRole('status')).toHaveText('Vault password changed.');
});

test('reveals hidden files in the same drive and clears previews and favorites when locked', async ({ page }) => {
  const state = await fixture(page);
  await page.emulateMedia({ colorScheme: 'dark' });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/files/');
  const disks = page.getByRole('group', { name: 'Disk usage' });
  await expect(disks).toContainText(/353[.,]3 GB of 494[.,]4 GB used/);
  await expect(page.getByRole('progressbar', { name: /disk usage$/ })).toHaveCount(2);
  const usage = await disks.boundingBox();
  const account = await page.getByText('Authentication disabled', { exact: true }).boundingBox();
  if (!usage || !account) throw new Error('Expected the disk usage and session footer to be visible.');
  expect(account.y + account.height).toBeGreaterThan(720);
  expect(account.y - (usage.y + usage.height)).toBeGreaterThanOrEqual(0);
  expect(account.y - (usage.y + usage.height)).toBeLessThan(32);

  const note = page.getByRole('button', { name: 'vault-note.txt', exact: true });
  const publicNote = page.getByRole('button', { name: 'public-note.txt', exact: true });
  await expect(publicNote).toBeVisible();
  await expect(note).toHaveCount(0);
  const vault = vaultButton(page);
  await expect(page.locator('.drive-top').getByRole('button', { name: 'Vault' })).toBeVisible();
  await expect(vault).toHaveAttribute('title', 'Unlock vault');
  await expect(vault).toHaveAttribute('aria-pressed', 'false');
  await expect(vault).toHaveCSS('background-image', /linear-gradient/);
  const lockedGradient = await vault.evaluate((element) => getComputedStyle(element).backgroundImage);
  const originalUrl = page.url();
  await vault.click();
  await page.getByLabel('Vault password', { exact: true }).fill('incorrect');
  await page.getByRole('button', { name: 'Unlock', exact: true }).click();
  await expect(page.getByRole('alert')).toHaveText('Incorrect vault password');
  await page.getByLabel('Vault password', { exact: true }).fill(password);
  await page.getByRole('button', { name: 'Unlock', exact: true }).click();
  await expect(note).toBeVisible();
  await expect(publicNote).toBeVisible();
  await expect(vault).toHaveAttribute('title', 'Lock vault');
  await expect(vault).toHaveAttribute('aria-pressed', 'true');
  await expect(vault).not.toHaveCSS('background-image', lockedGradient);
  await expect(page.getByRole('progressbar', { name: /disk usage$/ })).toHaveCount(2);
  await expect(page).toHaveURL(originalUrl);
  await note.dblclick();
  await expect(page.getByLabel('Edit file contents')).toHaveValue(privateText);
  await page.getByRole('button', { name: 'Close preview', exact: true }).click();
  await page.getByRole('button', { name: 'Favorite vault-note.txt', exact: true }).click();
  const storage = await page.evaluate(() => JSON.stringify({ ...localStorage, ...sessionStorage }));
  expect(storage).not.toContain(password);
  expect(storage).not.toContain(vaultCookieValue);
  expect(await page.evaluate(() => document.cookie)).not.toContain(vaultCookieName);
  expect(await page.context().cookies()).toContainEqual(expect.objectContaining({
    name: vaultCookieName, httpOnly: true, secure: true, expires: -1
  }));
  expect(storage).not.toContain(privateFile.entryId);
  await vault.click();
  await expect(vault).toHaveAttribute('aria-pressed', 'false');
  await expect(vault).toHaveCSS('background-image', lockedGradient);
  await expect(publicNote).toBeVisible();
  await expect(page.getByText(privateText, { exact: true })).toHaveCount(0);
  await expect(note).toHaveCount(0);
  expect(state.contentRequests()).toBeGreaterThan(0);

  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: 'Favorites' }).click();
  await expect(page.getByRole('heading', { name: 'Favorites' })).toBeVisible();
  await expect(note).toHaveCount(0);
  await unlock(page);
  await expect(note).toBeVisible();
  await expect(page.getByRole('heading', { name: 'Favorites' })).toBeVisible();
  await page.reload();
  await expect(vault).toHaveAttribute('aria-pressed', 'true');
  await expect(note).toHaveCount(0);
});

test('resumes an open hidden file after reload without another password', async ({ page }) => {
  const state = await fixture(page);
  await page.goto('/files/');
  await unlock(page);
  await page.getByRole('button', { name: 'vault-note.txt', exact: true }).dblclick();
  await expect(page).toHaveURL(/\/files\/vault-note\.txt$/);
  await expect(page.getByLabel('Edit file contents')).toHaveValue(privateText);
  await page.reload();
  await expect(vaultButton(page)).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByLabel('Edit file contents')).toHaveValue(privateText);
  expect(state.unlockRequests()).toBe(1);
  expect(state.lockRequests()).toBe(0);
});

test('hides and unhides a mixed selection of files and folders from its context menu', async ({ page }) => {
  await fixture(page);
  await page.goto('/files/');
  await unlock(page);
  const reportFolder = page.getByRole('button', { name: 'Reports', exact: true });
  const publicNote = page.getByRole('button', { name: 'public-note.txt', exact: true });
  const vaultNote = page.getByRole('button', { name: 'vault-note.txt', exact: true });
  await reportFolder.click();
  await publicNote.click({ modifiers: ['ControlOrMeta'] });
  await vaultNote.click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Unhide', exact: true })).toBeVisible();
  await expect(page.getByRole('menuitem', { name: 'Hide', exact: true })).toHaveCount(0);
  await page.keyboard.press('Escape');
  await vaultNote.click({ modifiers: ['ControlOrMeta'] });
  await publicNote.click({ button: 'right' });
  await expect(page.getByRole('menuitem', { name: 'Unhide 1 item', exact: true })).toBeVisible();
  await page.getByRole('menuitem', { name: 'Hide 2 items', exact: true }).click();
  await expect(reportFolder).toHaveAccessibleDescription('Hidden');
  await expect(publicNote).toHaveAccessibleDescription('Hidden');

  await vaultButton(page).click();
  await expect(reportFolder).toHaveCount(0);
  await expect(publicNote).toHaveCount(0);
  await unlock(page);
  await reportFolder.dblclick();
  const childNote = page.getByRole('button', { name: 'report.txt', exact: true });
  await expect(childNote).toHaveAccessibleDescription('Hidden');
  await vaultButton(page).click();
  await expect(page).toHaveURL(/\/files\/$/);
  await expect(childNote).toHaveCount(0);
  await unlock(page);
  await reportFolder.click();
  await publicNote.click({ modifiers: ['ControlOrMeta'] });
  await reportFolder.click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Unhide 2 items', exact: true }).click();
  await expect(reportFolder).not.toHaveAccessibleDescription('Hidden');
  await expect(publicNote).not.toHaveAccessibleDescription('Hidden');
  await expect(vaultNote).toHaveAccessibleDescription('Hidden');
  await vaultButton(page).click();
  await expect(reportFolder).toBeVisible();
  await expect(publicNote).toBeVisible();
});

test('opens the current directory menu from the drive footer and hides the directory', async ({ page }) => {
  await fixture(page);
  await page.goto('/files/');
  const reportFolder = page.getByRole('button', { name: folder.name, exact: true });
  const report = page.getByRole('button', { name: child.name, exact: true });
  const footer = page.locator('.drive-body .drive-footer');
  const folderActions = page.getByRole('menu', { name: 'Folder actions', exact: true });
  const makeHidden = folderActions.getByRole('menuitem', { name: 'Make hidden', exact: true });

  await reportFolder.dblclick();
  await expect(report).toBeVisible();
  await footer.click({ button: 'right' });
  await expect(folderActions.getByRole('menuitem', { name: 'New folder', exact: true })).toBeVisible();
  await expect(makeHidden).toHaveCount(0);
  await page.keyboard.press('Escape');

  const nav = page.getByRole('navigation', { name: 'Workspace', exact: true });
  await nav.getByRole('button', { name: 'My files', exact: true }).click();
  await expect(reportFolder).toBeVisible();
  await unlock(page);
  await footer.click({ button: 'right' });
  await expect(folderActions.getByRole('menuitem', { name: 'Create file', exact: true })).toBeVisible();
  await expect(makeHidden).toHaveCount(0);
  await page.keyboard.press('Escape');

  await reportFolder.dblclick();
  await expect(report).toBeVisible();
  await report.click({ button: 'right' });
  const reportActions = page.getByRole('menu', { name: `Actions for ${child.name}`, exact: true });
  await expect(reportActions.getByRole('menuitem', { name: 'Hide', exact: true })).toBeVisible();
  await expect(folderActions).toHaveCount(0);
  await page.keyboard.press('Escape');

  await footer.click({ button: 'right' });
  const hiddenRequest = page.waitForRequest(/\/arcdos\.files\.v1\.FileService\/SetEntriesHidden$/);
  await makeHidden.click();
  const request = fromBinary(SetEntriesHiddenRequestSchema, (await hiddenRequest).postDataBuffer() ?? Buffer.alloc(0));
  expect(request.entryIds).toEqual([folder.entryId]);
  expect(request.hidden).toBe(true);
  await expect(report).toHaveAccessibleDescription('Hidden');

  await vaultButton(page).click();
  await expect(page).toHaveURL(/\/files\/$/);
  await expect(reportFolder).toHaveCount(0);
  await expect(page.getByRole('button', { name: publicFile.name, exact: true })).toBeVisible();
});

test('keeps the vault and file map unlocked until manually locked', async ({ page }) => {
  await page.clock.install();
  const state = await fixture(page);
  await page.goto('/files/');
  await unlock(page);
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toBeVisible();
  const reports = page.getByRole('button', { name: 'Reports', exact: true });
  await reports.click();
  await page.getByRole('button', { name: 'Hide', exact: true }).click();
  await expect(reports).toHaveAccessibleDescription('Hidden');
  const launch = page.getByRole('searchbox', { name: 'Search workspace', exact: true });
  const map = page.getByRole('dialog', { name: 'Search workspace' });
  const mapFiles = map.getByRole('list', { name: 'Search matches' });
  const vaultOnly = map.getByRole('button', { name: 'Vaulted items only', exact: true });
  const privateNote = mapFiles.locator('.hit-open').filter({ hasText: /vault-note\.txt/ });
  const inherited = mapFiles.locator('.hit-open').filter({ hasText: 'report.txt' });
  const publicNote = mapFiles.locator('.hit-open').filter({ hasText: /public-note\.txt/ });
  await launch.click();
  await map.getByRole('button', { name: 'Split', exact: true }).click();
  await map.getByRole('button', { name: 'Search filters' }).click();
  await expect(privateNote).toBeVisible();
  await expect(vaultOnly).toHaveAttribute('aria-pressed', 'false');
  await page.keyboard.press('Escape');
  await publicNote.click();
  const selectedFile = map.getByRole('region', { name: 'Selected file' });
  await expect(selectedFile).toContainText('public-note.txt');
  await map.getByRole('button', { name: 'Search filters' }).click();
  await vaultOnly.click();
  await expect(vaultOnly).toHaveAttribute('aria-pressed', 'true');
  await expect(map.getByText('2 files', { exact: true })).toBeVisible();
  await expect(privateNote).toBeVisible();
  await expect(inherited).toBeVisible();
  await expect(publicNote).toHaveCount(0);
  await expect(selectedFile).toHaveCount(0);
  await vaultOnly.click();
  await expect(publicNote).toBeVisible();
  await vaultOnly.click();
  await page.clock.fastForward(901_000);
  await expect(privateNote).toBeVisible();
  await expect(vaultButton(page)).toHaveAttribute('aria-pressed', 'true');
  expect(state.lockRequests()).toBe(0);
  await map.getByRole('button', { name: 'Close search', exact: true }).click();
  await vaultButton(page).click();
  await expect(map).toHaveCount(0);
  await expect(vaultButton(page)).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByRole('button', { name: 'public-note.txt', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toHaveCount(0);
  await expect.poll(state.lockRequests).toBe(1);
  await launch.click();
  await map.getByRole('button', { name: 'Split', exact: true }).click();
  await expect(publicNote).toBeVisible();
  await expect(vaultOnly).toHaveCount(0);
  await expect(inherited).toHaveCount(0);
  await expect(map.getByText('vault-note.txt', { exact: true })).toHaveCount(0);
});

test('clears private previews when the server revokes the vault session', async ({ page }) => {
  await page.clock.install();
  const state = await fixture(page);
  await page.goto('/files/');
  await unlock(page);
  const note = page.getByRole('button', { name: 'vault-note.txt', exact: true });
  const preview = page.getByLabel('Edit file contents');
  await note.dblclick();
  await expect(preview).toHaveValue(privateText);
  state.revoke();
  await page.clock.fastForward(31_000);
  await expect(vaultButton(page)).toHaveAttribute('aria-pressed', 'false');
  await expect(note).toHaveCount(0);
  await expect(preview).toHaveCount(0);
  await expect(page.getByRole('button', { name: 'public-note.txt', exact: true })).toBeVisible();
});

test('retains the unlocked state when a manual lock request fails', async ({ page }) => {
  const state = await fixture(page);
  await page.goto('/files/');
  await unlock(page);
  state.rejectLock();
  await vaultButton(page).click();
  await expect(page.getByText('The file service did not respond. Try again.', { exact: true })).toBeVisible();
  await expect(vaultButton(page)).toHaveAttribute('aria-pressed', 'true');
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toBeVisible();
});

test('revokes the vault at Cloudflare sign-out and locks a subsequent sign-in', async ({ page, context }) => {
  const state = await fixture(page, 'cloudflare');
  await page.goto('/files/');
  await unlock(page);
  const otherTab = await context.newPage();
  await otherTab.goto('/files/');
  await expect(vaultButton(otherTab)).toHaveAttribute('aria-pressed', 'true');
  await otherTab.getByRole('button', { name: 'vault-note.txt', exact: true }).dblclick();
  await expect(otherTab.getByLabel('Edit file contents')).toHaveValue(privateText);

  await page.getByRole('button', { name: 'Sign out', exact: true }).filter({ visible: true }).click();
  await expect(page).toHaveTitle('Signed out of Access');
  await otherTab.bringToFront();
  await expect(otherTab.getByRole('button', { name: 'Sign in with Cloudflare Access' })).toBeVisible();
  await expect(otherTab.getByLabel('Edit file contents')).toHaveCount(0);
  expect(state.lockRequests()).toBe(1);
  expect(await context.cookies()).not.toContainEqual(expect.objectContaining({ name: vaultCookieName }));

  state.signIn();
  await page.goto('/files/');
  await expect(vaultButton(page)).toHaveAttribute('aria-pressed', 'false');
  await expect(page.getByRole('button', { name: 'vault-note.txt', exact: true })).toHaveCount(0);
});

test('links the workspace health indicator to the status page and updates after a retry', async ({ page }) => {
  await page.clock.install();
  await fixture(page);
  let ready = false;
  await page.route('**/arcdos.account.v1.HealthService/Check', (route) =>
    route.fulfill(wire(CheckResponseSchema, { ready })));
  await page.goto('/files/');
  await expect(page.getByRole('link', { name: 'Inactive', exact: true })).toHaveCSS('color', 'rgb(139, 52, 42)');
  ready = true;
  await page.clock.fastForward(30_000);
  const active = page.getByRole('link', { name: 'Active', exact: true });
  await expect(active).toHaveCSS('color', 'rgb(33, 69, 47)');
  await active.click();
  await expect(page).toHaveURL(/\/status\/$/);
  await expect(page.getByRole('heading', { name: 'Server status' })).toBeVisible();
});

test('resizes Info by pointer and keyboard and remembers the width', async ({ page }) => {
  await fixture(page);
  let contentRequests = 0;
  await page.route('**/api/files/v1/public-file-id/content', (route) => {
    contentRequests += 1;
    return route.fulfill({ contentType: 'text/plain', body: 'abc' });
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.goto('/files/');
  const note = page.getByRole('button', { name: 'public-note.txt', exact: true });
  const preview = page.getByRole('complementary', { name: 'public-note.txt' });
  const handle = page.getByRole('separator', { name: 'Resize info panel' });
  await expect(handle).toBeHidden();
  await note.click();
  await expect(note).toHaveAttribute('aria-pressed', 'true');
  await expect(preview).toHaveCount(0);
  const openInfo = async () => {
    await note.click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Info', exact: true }).click();
  };
  await openInfo();
  await expect(handle).toHaveAttribute('aria-valuenow', '368');
  const bounds = await handle.boundingBox();
  if (!bounds) throw new Error('Expected preview resize bounds.');
  const x = bounds.x + bounds.width / 2;
  const y = bounds.y + bounds.height / 2;
  await page.mouse.move(x, y);
  await page.mouse.down();
  await page.mouse.move(x - 80, y, { steps: 4 });
  await page.mouse.up();
  await expect(preview).toHaveCSS('width', '448px');
  await handle.press('Home');
  await expect(handle).toHaveAttribute('aria-valuenow', '224');
  await handle.press('End');
  await expect(handle).toHaveAttribute('aria-valuenow', '640');
  await handle.press('ArrowRight');
  await expect(handle).toHaveAttribute('aria-valuenow', '624');
  await page.reload();
  await openInfo();
  await expect(handle).toHaveAttribute('aria-valuenow', '624');
  await page.setViewportSize({ width: 920, height: 800 });
  await expect(handle).toHaveAttribute('aria-valuenow', '468');
  await page.setViewportSize({ width: 390, height: 844 });
  await expect(handle).toBeHidden();
  const mobilePreview = page.getByRole('dialog', { name: 'public-note.txt' });
  await expect(mobilePreview).toBeVisible();
  await expect(mobilePreview.getByText('Modified', { exact: true })).toBeVisible();
  expect(contentRequests).toBe(0);
});

test('filters Photos by vault visibility and navigates the filtered files', async ({ page }) => {
  await fixture(page);
  await page.setViewportSize({ width: 1280, height: 800 });
  const image = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAACklEQVR4nGNgAAIAAAUAAen63NgAAAAASUVORK5CYII=', 'base64');
  const media = ['open-photo.png', 'vault-photo.png'].map((name, index) => ({
    entry: { ...publicFile, entryId: `photo-${index}`, name, hidden: index === 1, sizeBytes: BigInt(image.length) },
    path: name
  }));
  await page.context().route('**/arcdos.search.v1.SearchService/ListVectorFiles', async (route) => {
    const headers = await route.request().allHeaders();
    const unlocked = headers.cookie?.includes(vaultCookie);
    await route.fulfill(wire(ListVectorFilesResponseSchema, { files: unlocked ? media : [media[0]] }));
  });
  await page.context().route('**/api/files/v1/photo-*/content', (route) => route.fulfill({ contentType: 'image/png', body: image }));
  await page.goto('/files/');
  await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: 'Photos' }).click();
  const visibility = page.getByRole('combobox', { name: 'Visibility', exact: true });
  const filters = page.getByRole('button', { name: 'Photo filters', exact: true });
  const closeFilters = page.getByRole('button', { name: 'Close photo filters', exact: true });
  const openPhoto = page.getByRole('button', { name: 'open-photo.png', exact: true });
  const vaultedPhoto = page.getByRole('button', { name: 'vault-photo.png', exact: true });
  await expect(openPhoto).toBeVisible();
  await filters.click();
  await visibility.selectOption('vaulted');
  await expect(page.getByText('Unlock the vault to view vaulted media.')).toBeVisible();
  await expect(vaultedPhoto).toHaveCount(0);
  await closeFilters.click();
  await unlock(page);
  await filters.click();
  await expect(visibility).toHaveValue('vaulted');
  await expect(vaultedPhoto).toBeVisible();
  await expect(openPhoto).toHaveCount(0);
  await visibility.selectOption('open');
  await expect(openPhoto).toBeVisible();
  await expect(vaultedPhoto).toHaveCount(0);
  await visibility.selectOption('all');
  await closeFilters.click();
  await openPhoto.dblclick();
  const preview = page.getByRole('dialog', { name: 'open-photo.png' });
  await preview.getByRole('button', { name: 'Next file' }).click();
  await expect(page.getByRole('dialog', { name: 'vault-photo.png' })).toBeVisible();
});
