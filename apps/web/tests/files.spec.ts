import { expect, test, type Page } from '@playwright/test';

const token = process.env.ARCDOS_E2E_DEV_TOKEN ?? '';
const withoutAuth = process.env.ARCDOS_E2E_AUTH_DISABLED === 'true';
const newName = () => `browser-${crypto.randomUUID().slice(0, 8)}`;

async function connect(page: Page, fromStatus = false) {
  if (fromStatus) {
    await page.goto('/status/');
    await page.getByRole('link', { name: 'Open file manager' }).click();
  } else {
    await page.goto('/files/');
  }
  if (!withoutAuth) {
    await page.getByLabel('Development token').fill(token);
    await page.getByRole('button', { name: 'Connect', exact: true }).click();
  }
  await expect(page.getByRole('heading', { name: 'My files', exact: true })).toBeVisible();
  await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();
}

async function createFolder(page: Page, name: string) {
  const canvas = page.getByRole('region', { name: 'File entries' });
  const bounds = await canvas.boundingBox();
  if (!bounds) throw new Error('The file canvas is missing');
  await page.mouse.click(bounds.x + bounds.width / 2, bounds.y + bounds.height - 8, { button: 'right' });
  await page.getByRole('menuitem', { name: 'New folder' }).click();
  const dialog = page.getByRole('dialog', { name: 'New folder' });
  await dialog.getByLabel('Folder name').fill(name);
  await dialog.getByRole('button', { name: 'Create folder' }).click();
  await expect(dialog).toBeHidden();
  await expect(page.getByRole('button', { name, exact: true })).toBeVisible();
}

async function openFolder(page: Page, name: string) {
  await page.getByRole('button', { name, exact: true }).dblclick();
  await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
}

test.describe('file manager against synthetic storage', () => {
  test.skip(!token && !withoutAuth, 'Set ARCDOS_E2E_DEV_TOKEN or ARCDOS_E2E_AUTH_DISABLED=true for synthetic file API tests.');

  test('uploads, previews, downloads, copies, renames, trashes and restores files', async ({ page }) => {
    test.setTimeout(60_000);
    await connect(page, true);
    const folder = newName();
    await createFolder(page, folder);
    await openFolder(page, folder);
    await expect(page).toHaveURL(new RegExp(`/files/${folder}$`));
    await page.goBack();
    await expect(page.getByRole('heading', { name: 'My files' })).toBeVisible();
    await page.goForward();
    await expect(page.getByRole('heading', { name: folder })).toBeVisible();

    await page.getByRole('region', { name: 'File entries' }).click({ button: 'right', position: { x: 20, y: 80 } });
    await page.getByRole('menuitem', { name: 'Create file' }).click();
    const createFile = page.getByRole('dialog', { name: 'Create file' });
    await createFile.getByLabel('File name').fill('empty.txt');
    await createFile.getByRole('button', { name: 'Create file' }).click();
    await expect(page.getByRole('button', { name: 'empty.txt', exact: true })).toBeVisible();

    await page.locator('input[type="file"]').setInputFiles([
      { name: 'hello.txt', mimeType: 'text/plain', buffer: Buffer.from('ArcDOS browser fixture') },
      { name: 'second.txt', mimeType: 'text/plain', buffer: Buffer.from('Another browser fixture') }
    ]);
    await expect(page.getByRole('button', { name: 'second.txt', exact: true })).toBeVisible();
    await expect(page.getByRole('button', { name: 'hello.txt', exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'hello.txt', exact: true }).click();
    const preview = page.getByRole('complementary', { name: 'hello.txt' });
    await expect(preview.getByLabel('File contents')).toHaveText('ArcDOS browser fixture');
    const downloadEvent = page.waitForEvent('download');
    await preview.getByRole('button', { name: 'Download', exact: true }).click();
    const download = await downloadEvent;
    expect(download.suggestedFilename()).toBe('hello.txt');
    await preview.getByRole('button', { name: 'Close preview' }).click();

    const workspace = page.getByRole('navigation', { name: 'Workspace', exact: true });
    await page.getByRole('button', { name: 'Favorite hello.txt', exact: true }).click();
    await workspace.getByRole('button', { name: 'Favorites' }).click();
    await expect(page.getByRole('button', { name: 'hello.txt', exact: true })).toBeVisible();
    await workspace.getByRole('button', { name: 'Recent' }).click();
    await expect(page.getByRole('button', { name: 'hello.txt', exact: true })).toBeVisible();
    await workspace.getByRole('button', { name: 'My files' }).click();
    await openFolder(page, folder);

    await createFolder(page, 'Destination');
    await page.getByRole('button', { name: 'hello.txt', exact: true }).press('Space');
    await page.getByRole('button', { name: 'Copy', exact: true }).click();
    await openFolder(page, 'Destination');
    await page.getByRole('button', { name: 'Paste', exact: true }).click();
    await page.getByRole('button', { name: 'hello.txt', exact: true }).press('Space');
    await page.getByRole('button', { name: 'Rename', exact: true }).click();
    const rename = page.getByRole('dialog', { name: 'Rename item' });
    await rename.getByLabel('Name', { exact: true }).fill('renamed.txt');
    await rename.getByRole('button', { name: 'Save name' }).click();
    await expect(page.getByRole('button', { name: 'renamed.txt', exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'renamed.txt', exact: true }).press('Space');
    await page.getByRole('button', { name: 'Trash', exact: true }).last().click();
    await page.getByRole('dialog', { name: 'Move to trash' }).getByRole('button', { name: 'Move to trash' }).click();
    await expect(page.getByRole('button', { name: 'renamed.txt', exact: true })).toBeHidden();
    await workspace.getByRole('button', { name: 'Rubbish bin' }).click();
    await expect(page.getByText('Items are permanently deleted after 30 days.', { exact: true })).toBeVisible();
    await page.getByRole('button', { name: 'renamed.txt', exact: true }).press('Space');
    await page.getByRole('button', { name: 'Restore', exact: true }).click();
    await expect(page.getByRole('button', { name: 'renamed.txt', exact: true })).toBeHidden();

    await workspace.getByRole('button', { name: 'My files' }).click();
    await openFolder(page, folder);
    await openFolder(page, 'Destination');
    await expect(page.getByRole('button', { name: 'renamed.txt', exact: true })).toBeVisible();
    await page.setViewportSize({ width: 390, height: 844 });
    const transfers = page.getByRole('button', { name: /^Transfers,/ });
    await transfers.click();
    const details = page.locator('#transfer-jobs');
    await expect(details).toBeVisible();
    const bounds = await details.boundingBox();
    expect(bounds?.x).toBeGreaterThanOrEqual(0);
    expect(bounds && bounds.x + bounds.width).toBeLessThanOrEqual(390);
    await transfers.click();
    await expect(page.getByRole('searchbox', { name: 'Filter files' })).toBeHidden();
    await page.getByRole('button', { name: 'File options', exact: true }).click();
    await page.getByRole('button', { name: 'Grid view' }).click();
    await expect(page.getByRole('button', { name: 'Grid view' })).toHaveAttribute('aria-pressed', 'true');
    await page.getByRole('button', { name: 'Close file options', exact: true }).click();
    await expect(page.getByRole('button', { name: 'Favorite renamed.txt' })).toHaveCount(0);
    await page.getByRole('button', { name: 'renamed.txt', exact: true }).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Add to favorites' }).click();
    await page.getByRole('button', { name: 'renamed.txt', exact: true }).click({ button: 'right' });
    await expect(page.getByRole('menuitem', { name: 'Remove from favorites' })).toBeVisible();
    await page.keyboard.press('Escape');
    await page.getByRole('button', { name: 'File options', exact: true }).click();
    await page.getByRole('searchbox', { name: 'Filter files' }).fill('nothing matches this');
    await page.getByRole('button', { name: 'Close file options', exact: true }).click();
    await expect(page.getByRole('button', { name: 'renamed.txt', exact: true })).toBeHidden();
    expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBe(true);
    if (token) expect(await page.evaluate((secret) => JSON.stringify(localStorage).includes(secret), token)).toBe(false);
  });

  test('opens named file paths and confirms upload replacement', async ({ page }) => {
    await connect(page);
    const folder = `${newName()} 資料`;
    const name = 'report #1 100%.txt';
    await createFolder(page, folder);
    await openFolder(page, folder);
    await createFolder(page, 'Nested');
    await openFolder(page, 'Nested');
    const path = `/files/${encodeURIComponent(folder)}/Nested/${encodeURIComponent(name)}`;
    const upload = (contents: string) => page.locator('input[type="file"]').setInputFiles({
      name, mimeType: 'text/plain', buffer: Buffer.from(contents)
    });
    await upload('original fixture');
    const item = page.getByRole('button', { name, exact: true });
    await item.dblclick();
    await expect.poll(() => new URL(page.url()).pathname).toBe(path);
    const openedFile = page.getByRole('dialog', { name });
    await expect(openedFile.getByLabel('File contents')).toHaveText('original fixture');
    await page.reload();
    if (!withoutAuth) {
      await page.getByLabel('Development token').fill(token);
      await page.getByRole('button', { name: 'Connect', exact: true }).click();
    }
    const preview = page.getByRole('complementary', { name });
    await expect(openedFile.getByLabel('File contents')).toHaveText('original fixture');
    await openedFile.getByRole('button', { name: 'Close preview' }).click();
    await expect(openedFile).toBeHidden();
    await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();

    const cancel = page.waitForEvent('dialog').then((dialog) => dialog.dismiss());
    await upload('declined fixture');
    await cancel;
    await expect(page.getByRole('button', { name: 'Transfers, 0 of 1 complete' })).toHaveText('0/1');
    await item.click();
    await expect(preview.getByLabel('File contents')).toHaveText('original fixture');
    await preview.getByRole('button', { name: 'Close preview' }).click();

    const confirm = page.waitForEvent('dialog').then(async (dialog) => {
      expect(dialog.message()).toContain(`Nested/${name}`);
      await dialog.accept();
    });
    await upload('replacement fixture');
    await confirm;
    await expect(page.getByRole('button', { name: 'Transfers, 1 of 1 complete' })).toHaveText('1/1');
    await item.dblclick();
    await expect(openedFile.getByLabel('File contents')).toHaveText('replacement fixture');
    await openedFile.getByRole('button', { name: 'Close preview' }).click();
    await expect(item).toBeVisible();
  });

  test('selects folders on click and offers preview, rename, and delete in the context menu', async ({ page }) => {
    await connect(page);
    const name = newName();
    await createFolder(page, name);
    const folder = page.getByRole('button', { name, exact: true });
    const actions = page.getByRole('menu', { name: `Actions for ${name}` });
    const preview = page.getByRole('complementary', { name, exact: true });
    await folder.click();
    await expect(folder).toHaveAttribute('aria-pressed', 'true');
    await expect(preview).toHaveCount(0);

    await folder.press('Shift+F10');
    await expect(actions.getByRole('menuitem', { name: 'Preview' })).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(actions).toBeHidden();
    await expect(folder).toBeFocused();
    await folder.click({ button: 'right' });
    await actions.getByRole('menuitem', { name: 'Preview' }).click();
    await expect(preview).toBeVisible();
    await preview.getByRole('button', { name: 'Close preview' }).click();

    await folder.dblclick();
    await expect(page.getByRole('heading', { name, exact: true })).toBeVisible();
    await page.goBack();
    await folder.click({ button: 'right' });
    await actions.getByRole('menuitem', { name: 'Rename' }).click();
    const rename = page.getByRole('dialog', { name: 'Rename item' });
    const newFolder = `${name}-renamed`;
    await rename.getByLabel('Name', { exact: true }).fill(newFolder);
    await rename.getByRole('button', { name: 'Save name' }).click();
    const renamed = page.getByRole('button', { name: newFolder, exact: true });
    await renamed.click({ button: 'right' });
    await page.getByRole('menu', { name: `Actions for ${newFolder}` }).getByRole('menuitem', { name: 'Delete' }).click();
    const trash = page.getByRole('dialog', { name: 'Move to trash' });
    await trash.getByRole('button', { name: 'Move to trash' }).click();
    await expect(renamed).toHaveCount(0);
  });

  test('notifies when a second client changes the folder', async ({ page, request }) => {
    const watched = page.waitForResponse('**/arcdos.files.v1.FileService/ListChanges');
    await connect(page);
    await watched;
    const headers: Record<string, string> = { 'Connect-Protocol-Version': '1' };
    if (withoutAuth) headers['X-ArcDOS-Request'] = '1';
    else headers.Authorization = `Bearer ${token}`;
    const root = await request.post('/arcdos.files.v1.FileService/GetEntry', { headers, data: {} });
    expect(root.ok()).toBe(true);
    const folder = newName();
    const revision = (await root.json()).entry.revision as string;
    const created = await request.post('/arcdos.files.v1.FileService/CreateDirectory', {
      headers, data: { name: folder, expectedParentRevision: revision }
    });
    expect(created.ok()).toBe(true);
    await page.getByRole('button', { name: 'Refresh files' }).click({ timeout: 15_000 });
    await expect(page.getByRole('button', { name: folder, exact: true })).toBeVisible();
  });
});
