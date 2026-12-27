import { samplePdf } from './sample-pdf';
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

  test('right-click permanently deletes selected items returned by the rubbish bin', async ({ page }) => {
    await connect(page);
    const names = [newName(), newName()];
    for (const name of names) await createFolder(page, name);
    const item = (name: string) => page.getByRole('button', { name, exact: true });
    await item(names[0]).click();
    await item(names[1]).click({ modifiers: ['ControlOrMeta'] });
    await page.getByRole('button', { name: 'Trash', exact: true }).click();
    await page.getByRole('dialog', { name: 'Move to trash' }).getByRole('button', { name: 'Move to trash' }).click();
    await expect(item(names[0])).toHaveCount(0);
    await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: 'Rubbish bin' }).click();
    await item(names[0]).click();
    await item(names[1]).click({ modifiers: ['ControlOrMeta'] });
    await item(names[1]).click({ button: 'right' });
    const action = page.getByRole('menuitem', { name: 'Delete permanently', exact: true });
    await expect(action).toBeEnabled();
    await action.click();
    const confirmation = page.getByRole('dialog', { name: 'Delete permanently?' });
    await expect(confirmation).toContainText('2 selected items');
    await confirmation.getByRole('button', { name: 'Delete permanently' }).click();
    for (const name of names) await expect(item(name)).toHaveCount(0);
  });

  test('uploads, shows file info, downloads, copies, renames, trashes and restores files', async ({ page }) => {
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
    await page.getByRole('button', { name: 'hello.txt', exact: true }).click({ button: 'right' });
    await page.getByRole('menuitem', { name: 'Info', exact: true }).click();
    const preview = page.getByRole('complementary', { name: 'hello.txt' });
    await expect(preview.getByText('Size', { exact: true })).toBeVisible();
    await expect(preview.getByLabel('File contents')).toHaveCount(0);
    const downloadEvent = page.waitForEvent('download');
    await preview.getByRole('button', { name: 'Download', exact: true }).click();
    const download = await downloadEvent;
    expect(download.suggestedFilename()).toBe('hello.txt');
    await preview.getByRole('button', { name: 'Close info' }).click();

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
    await expect(openedFile.getByLabel('Edit file contents')).toHaveValue('original fixture');
    await page.reload();
    if (!withoutAuth) {
      await page.getByLabel('Development token').fill(token);
      await page.getByRole('button', { name: 'Connect', exact: true }).click();
    }
    await expect(openedFile.getByLabel('Edit file contents')).toHaveValue('original fixture');
    await openedFile.getByRole('button', { name: 'Close preview' }).click();
    await expect(openedFile).toBeHidden();
    await expect(page.getByRole('button', { name: 'Upload', exact: true })).toBeEnabled();

    const cancel = page.waitForEvent('dialog').then((dialog) => dialog.dismiss());
    await upload('declined fixture');
    await cancel;
    await expect(page.getByRole('button', { name: 'Transfers, 0 of 1 complete' })).toHaveText('0/1');
    await item.dblclick();
    await expect(openedFile.getByLabel('Edit file contents')).toHaveValue('original fixture');
    await openedFile.getByRole('button', { name: 'Close preview' }).click();

    const confirm = page.waitForEvent('dialog').then(async (dialog) => {
      expect(dialog.message()).toContain(`Nested/${name}`);
      await dialog.accept();
    });
    await upload('replacement fixture');
    await confirm;
    await expect(page.getByRole('button', { name: 'Transfers, 1 of 1 complete' })).toHaveText('1/1');
    await item.dblclick();
    await expect(openedFile.getByLabel('Edit file contents')).toHaveValue('replacement fixture');
    await openedFile.getByRole('button', { name: 'Close preview' }).click();
    await expect(item).toBeVisible();
  });

  test('selects folders on click and offers info, rename, and delete in the context menu', async ({ page }) => {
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
    await expect(actions.getByRole('menuitem', { name: 'Info' })).toBeFocused();
    await page.keyboard.press('Escape');
    await expect(actions).toBeHidden();
    await expect(folder).toBeFocused();
    await folder.click({ button: 'right' });
    await actions.getByRole('menuitem', { name: 'Info' }).click();
    await expect(preview).toBeVisible();
    await preview.getByRole('button', { name: 'Close info' }).click();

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

  test('remembers whether one click or a double click opens folders and files', async ({ page }) => {
    await connect(page);
    const name = newName();
    const path = `/files/${name}`;
    const folder = page.getByRole('button', { name, exact: true });
    const note = page.getByRole('button', { name: 'note.txt', exact: true });
    const viewer = page.getByRole('dialog', { name: 'note.txt', exact: true });
    const settings = page.getByRole('dialog', { name: 'Settings', exact: true });
    const setting = settings.getByRole('switch', { name: 'Open files and folders with one click', exact: true });
    const showSettings = () => page.getByRole('button', { name: 'Settings', exact: true }).click();
    const closeSettings = () => settings.getByRole('button', { name: 'Done', exact: true }).click();

    await createFolder(page, name);
    await folder.click();
    await expect(folder).toHaveAttribute('aria-pressed', 'true');
    await expect(page).toHaveURL(/\/files\/$/);
    await openFolder(page, name);
    await page.locator('input[type="file"]').setInputFiles({
      name: 'note.txt', mimeType: 'text/plain', buffer: Buffer.from('Click preference test')
    });
    await expect(note).toBeVisible();
    await showSettings();
    await expect(setting).toHaveAttribute('aria-checked', 'false');
    await setting.click();
    await expect(setting).toHaveAttribute('aria-checked', 'true');
    await closeSettings();

    await connect(page);
    await showSettings();
    await expect(setting).toHaveAttribute('aria-checked', 'true');
    await closeSettings();
    await folder.click({ modifiers: ['Shift'] });
    await expect(folder).toHaveAttribute('aria-pressed', 'true');
    await expect(page).toHaveURL(/\/files\/$/);
    await folder.click();
    await expect(page).toHaveURL(new RegExp(`${path}$`));
    await note.click();
    await expect(page).toHaveURL(new RegExp(`${path}/note\\.txt$`));
    await expect(viewer.getByLabel('Edit file contents')).toHaveValue('Click preference test');
    await viewer.getByRole('button', { name: 'Close preview', exact: true }).click();
    await expect(viewer).toBeHidden();

    await showSettings();
    await setting.click();
    await expect(setting).toHaveAttribute('aria-checked', 'false');
    await closeSettings();
    await note.click();
    const preview = page.getByRole('complementary', { name: 'note.txt', exact: true });
    await expect(note).toHaveAttribute('aria-pressed', 'true');
    await expect(preview).toHaveCount(0);
    await expect(page).toHaveURL(new RegExp(`${path}$`));
    await note.dblclick();
    await expect(viewer.getByLabel('Edit file contents')).toHaveValue('Click preference test');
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

  test('opens text files in the editor and previews PDFs in the same fullscreen viewer', async ({ page }) => {
    await connect(page);
    await page.getByRole('button', { name: 'Settings', exact: true }).click();
    const settings = page.getByRole('dialog', { name: 'Settings' });
    await settings.getByLabel('Appearance').selectOption('dark');
    await settings.getByLabel('GIF autoplay').selectOption('off');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
    await settings.getByRole('button', { name: 'Done' }).click();
    await page.getByRole('button', { name: 'Settings', exact: true }).click();
    await expect(settings.getByLabel('GIF autoplay')).toHaveValue('off');
    await settings.getByRole('button', { name: 'Done' }).click();

    const folder = newName();
    await createFolder(page, folder);
    await openFolder(page, folder);
    await page.locator('input[type="file"]').setInputFiles([
      { name: 'a-note.txt', mimeType: 'text/plain', buffer: Buffer.from('initial contents') },
      { name: 'b-document.pdf', mimeType: 'application/pdf', buffer: samplePdf() }
    ]);
    const note = page.getByRole('button', { name: 'a-note.txt', exact: true });
    const document = page.getByRole('button', { name: 'b-document.pdf', exact: true });
    await expect(document).toBeVisible();
    await note.click();
    const readOnly = page.getByRole('complementary', { name: 'a-note.txt' });
    await expect(readOnly.getByLabel('File contents')).toHaveText('initial contents');
    await expect(readOnly.getByRole('textbox')).toHaveCount(0);
    await expect(readOnly.getByRole('button', { name: 'Edit text' })).toHaveCount(0);
    await readOnly.getByRole('button', { name: 'Close preview' }).click();

    await note.dblclick();
    const text = page.getByRole('dialog', { name: 'a-note.txt' });
    const editor = text.getByLabel('Edit file contents');
    await expect(editor).toHaveValue('initial contents');
    await expect(text.getByRole('button', { name: 'Previous file' })).toBeDisabled();
    await expect(text.getByRole('button', { name: 'Save changes' })).toBeDisabled();
    await editor.fill('saved contents');
    await text.getByRole('button', { name: 'Save changes' }).click();
    await expect(editor).toHaveValue('saved contents');

    await text.getByRole('button', { name: 'Next file' }).click();
    const pdf = page.getByRole('dialog', { name: 'b-document.pdf' });
    await expect(pdf.getByRole('img', { name: 'b-document.pdf, page 1' })).toBeVisible();
    await pdf.getByRole('button', { name: 'Next PDF page' }).click();
    await expect(pdf.getByRole('img', { name: 'b-document.pdf, page 2' })).toBeVisible();
    await expect(pdf.getByRole('button', { name: 'Next file' })).toBeDisabled();
    await pdf.getByRole('button', { name: 'Previous file' }).click();
    await expect(editor).toHaveValue('saved contents');
    await text.getByRole('button', { name: 'Close preview' }).click();

    await page.getByRole('button', { name: 'View My files storage breakdown' }).click();
    const storage = page.getByRole('dialog', { name: 'My files storage' });
    await expect(storage.getByRole('img', { name: 'Storage usage by file type' })).toBeVisible();
    await expect(storage.getByText('Documents', { exact: true })).toBeVisible();
    await storage.getByRole('button', { name: 'Done' }).click();

    await page.locator('input[type="file"]').setInputFiles({
      name: 'motion.gif', mimeType: 'image/gif',
      buffer: Buffer.from('R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7', 'base64')
    });
    const gif = page.getByRole('button', { name: 'motion.gif', exact: true });
    await expect(gif).toBeVisible();
    const cache = page.waitForResponse((response) =>
      response.ok() && response.url().endsWith('/thumbnail') && response.headers()['content-type'] === 'image/webp');
    await page.getByRole('button', { name: 'Grid view', exact: true }).click();
    await cache;
    await expect(gif.locator('img')).toBeVisible();
    await gif.dblclick();
    const animation = page.getByRole('dialog', { name: 'motion.gif' });
    await expect(animation.getByRole('img', { name: 'motion.gif' })).toBeVisible();
    await animation.getByRole('button', { name: 'Play GIF', exact: true }).click();
    await expect(animation.getByRole('button', { name: 'Pause GIF', exact: true })).toBeVisible();
  });

  test('keeps PDF thumbnails in this browser across reloads and renders text file icons', async ({ page }) => {
    await connect(page);
    const folder = newName();
    await createFolder(page, folder);
    await openFolder(page, folder);
    await page.locator('input[type="file"]').setInputFiles([
      { name: 'note.txt', mimeType: 'text/plain', buffer: Buffer.from('synthetic note') },
      { name: 'document.pdf', mimeType: 'application/pdf', buffer: samplePdf() }
    ]);
    const pdf = page.getByRole('button', { name: 'document.pdf', exact: true });
    const note = page.getByRole('button', { name: 'note.txt', exact: true });
    await expect(pdf).toBeVisible();
    await expect(note).toBeVisible();

    await page.getByRole('button', { name: 'Grid view', exact: true }).click();
    const cover = pdf.locator('img');
    await expect(cover).toBeVisible();
    await expect.poll(() => cover.evaluate((image: HTMLImageElement) => {
      if (!image.complete || !image.naturalWidth) return false;
      const sample = window.document.createElement('canvas');
      sample.width = sample.height = 1;
      const context = sample.getContext('2d')!;
      context.drawImage(image, Math.floor(image.naturalWidth / 2), Math.floor(image.naturalHeight / 2), 1, 1, 0, 0, 1, 1);
      const [red, green, blue] = context.getImageData(0, 0, 1, 1).data;
      return red > 220 && green < 30 && blue < 30;
    })).toBe(true);
    await expect(note.locator('.entry-icon svg')).toBeVisible();
    await expect(note.locator('img')).toHaveCount(0);

    const requests: string[] = [];
    await page.route(/\/api\/files\/v1\/[^/]+\/(?:content|thumbnail)$/, (route) => {
      requests.push(route.request().method());
      return route.abort();
    });
    await page.reload();
    if (!withoutAuth) {
      await page.getByLabel('Development token').fill(token);
      await page.getByRole('button', { name: 'Connect', exact: true }).click();
    }
    await expect(cover).toBeVisible();
    await expect(note.locator('img')).toHaveCount(0);
    expect(requests).toEqual([]);
  });

  test('shows an upload in another browser tab while retaining controls in the source tab', async ({ context, page }) => {
    await connect(page);
    const folder = newName();
    await createFolder(page, folder);
    await openFolder(page, folder);
    const pending = Promise.withResolvers<void>();
    const release = Promise.withResolvers<void>();
    const name = `${newName()}.txt`;
    await page.route('**/api/files/v1/uploads/*', async (route) => {
      pending.resolve();
      await release.promise;
      await route.continue();
    });

    try {
      await page.locator('input[type="file"]').setInputFiles({
        name, mimeType: 'text/plain', buffer: Buffer.from('synthetic active upload')
      });
      await pending.promise;
      const observer = await context.newPage();
      await connect(observer);
      await observer.getByRole('button', { name: /1 active on other devices or tabs/ }).click();
      const others = observer.getByRole('list', { name: 'Transfers on other devices and tabs' });
      await expect(others).toContainText(name);
      await expect(others.getByRole('progressbar', { name: `Uploading ${name}` })).toBeVisible();
      await expect(others.getByRole('button', { name: /Cancel/ })).toHaveCount(0);

      release.resolve();
      await expect(page.getByRole('button', { name: 'Transfers, 1 of 1 complete' })).toBeVisible();
      await expect(others).toHaveCount(0);
    } finally {
      release.resolve();
    }
  });
});
