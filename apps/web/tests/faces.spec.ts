import { readFile } from 'node:fs/promises';
import { create, fromBinary, toBinary, type DescMessage, type MessageInitShape } from '@bufbuild/protobuf';
import { expect, test, type Page } from '@playwright/test';
import {
  EntryKind, GetEntryRequestSchema, GetEntryResponseSchema, ListEntriesResponseSchema,
  ListChangesResponseSchema, ListWorkspacesResponseSchema
} from '../src/lib/gen/arcdos/files/v1/files_pb';
import {
  FaceScanStatus, FaceWorkerStatus, GetIndexingStatusResponseSchema, GetPhotoFacesRequestSchema, GetPhotoFacesResponseSchema,
  ListVectorFilesResponseSchema, UpdatePhotoFaceRequestSchema, UpdatePhotoFaceResponseSchema,
  PhotoFaceSchema
} from '../src/lib/gen/arcdos/search/v1/search_pb';

const wire = <D extends DescMessage>(schema: D, data?: MessageInitShape<D>) => ({
  contentType: 'application/proto', body: Buffer.from(toBinary(schema, create(schema, data)))
});
const root = { entryId: 'root', revision: 'r1', kind: EntryKind.DIRECTORY };
const photo = { entryId: 'photo', parentId: 'root', revision: 'r1', name: 'group-photo.png', kind: EntryKind.FILE, sizeBytes: 100n };
const other = { ...photo, entryId: 'other', name: 'no-faces.png' };

async function fixture(page: Page, pending = false) {
  const image = await readFile(new URL('./fixtures/graph-photo.png', import.meta.url));
  let faces = [
    create(PhotoFaceSchema, { faceId: 'named', groupId: 'maya', groupName: 'Maya', left: .03, top: .1, right: .45, bottom: .7 }),
    create(PhotoFaceSchema, { faceId: 'new', groupId: 'unassigned', left: .55, top: .15, right: .95, bottom: .75 })
  ];
  const corrections: ReturnType<typeof fromBinary<typeof UpdatePhotoFaceRequestSchema>>[] = [];
  let reads = 0;
  let scanComplete = !pending;
  let reject = false;
  await page.route('**/auth/session', route => route.fulfill({ json: { mode: 'disabled', files_enabled: true } }));
  await page.route('**/arcdos.files.v1.WorkspaceService/ListWorkspaces', route => route.fulfill(wire(ListWorkspacesResponseSchema, {
    workspaces: [{ workspaceId: 'primary', name: 'My files', defaultWorkspace: true }]
  })));
  await page.route(/\/arcdos\.(files|search)\.v1\.(FileService|SearchService)\/[A-Za-z]+$/, async route => {
    const body = route.request().postDataBuffer() ?? Buffer.alloc(0);
    switch (new URL(route.request().url()).pathname.split('/').at(-1)) {
      case 'GetEntry': {
        const request = fromBinary(GetEntryRequestSchema, body);
        const found = [photo, other].find(entry => entry.entryId === request.entryId || entry.name === request.path.at(-1));
        return route.fulfill(wire(GetEntryResponseSchema, { entry: found ?? root }));
      }
      case 'ListEntries': return route.fulfill(wire(ListEntriesResponseSchema, { entries: [photo, other], totalEntries: 2n }));
      case 'ListChanges': return route.fulfill(wire(ListChangesResponseSchema));
      case 'GetIndexingStatus': return route.fulfill(wire(GetIndexingStatusResponseSchema));
      case 'ListVectorFiles': return route.fulfill(wire(ListVectorFilesResponseSchema, {
        files: [photo, other].map(entry => ({ entry, path: entry.name, faces: entry === photo ? faces : [] }))
      }));
      case 'GetPhotoFaces': {
        const request = fromBinary(GetPhotoFacesRequestSchema, body);
        expect(request.expectedRevision).toBe('r1');
        reads += 1;
        return route.fulfill(wire(GetPhotoFacesResponseSchema, {
          faces: request.entryId === photo.entryId && scanComplete ? faces : [], scanComplete,
          groups: [{ groupId: 'maya', name: 'Maya' }, { groupId: 'unassigned' }, { groupId: 'noah', name: 'Noah' }]
        }));
      }
      case 'UpdatePhotoFace': {
        const request = fromBinary(UpdatePhotoFaceRequestSchema, body);
        expect(request.entryId).toBe(photo.entryId);
        expect(request.expectedRevision).toBe(photo.revision);
        corrections.push(request);
        if (reject) return route.fulfill({ status: 409, json: { code: 'aborted', message: 'The picture changed. Reopen it before saving.' } });
        faces = faces.map(face => {
          if (face.faceId !== request.faceId) return face;
          switch (request.change.case) {
            case 'groupName': return { ...face, groupName: request.change.value, manual: true };
            case 'moveToGroup': return { ...face, groupId: request.change.value, groupName: 'Noah', manual: true };
            case 'separate': return { ...face, groupId: 'fresh-group', groupName: '', manual: true };
            case 'hidden': return { ...face, hidden: request.change.value, manual: true };
          }
          return face;
        });
        return route.fulfill(wire(UpdatePhotoFaceResponseSchema, { face: faces.find(face => face.faceId === request.faceId) }));
      }
      default: return route.fulfill({ status: 501, json: { code: 'unimplemented' } });
    }
  });
  await page.route('**/api/files/v1/*/content', route => route.fulfill({ contentType: 'image/png', body: image }));
  return { reads: () => reads, corrections, complete: () => { scanComplete = true; }, reject: () => { reject = true; } };
}

for (const source of ['files', 'photo info', 'photos', 'fullscreen'] as const) {
  test(`shows face borders only in Faces and opens selected face details from ${source}`, async ({ page }, testInfo) => {
    const state = await fixture(page);
    await page.setViewportSize({ width: 1280, height: 900 });
    await page.goto(source === 'fullscreen' ? '/files/group-photo.png' : '/files/');
    if (source === 'photos' || source === 'photo info') {
      await page.getByRole('navigation', { name: 'Workspace', exact: true }).getByRole('button', { name: 'Photos', exact: true }).click();
    }
    const info = source === 'files' || source === 'photo info';
    const tile = page.getByRole('button', { name: photo.name, exact: true });
    if (info) {
      await tile.click({ button: 'right' });
      await page.getByRole('menuitem', { name: 'Info', exact: true }).click();
    } else if (source === 'photos') {
      await tile.dblclick();
    }
    const preview = info ? page.getByRole('complementary', { name: photo.name }) : page.getByRole('dialog', { name: photo.name });
    await expect(preview).toBeVisible();
    if (info) {
      const image = preview.getByRole('img', { name: photo.name, exact: true });
      await expect(image).toBeVisible();
      expect((await image.boundingBox())?.height).toBeLessThanOrEqual(160);
      await expect(preview.getByText('Dimensions', { exact: true })).toBeVisible();
    }
    await expect(preview.getByRole('tab', { name: 'Details', exact: true })).toHaveAttribute('aria-selected', 'true');
    await expect(preview.locator('.face-box')).toHaveCount(0);
    expect(state.reads()).toBe(0);
    await preview.getByRole('tab', { name: 'Faces', exact: true }).click();
    await expect(preview.locator('.face-box')).toHaveCount(2);
    const grid = preview.getByLabel('Detected faces', { exact: true });
    await expect(grid.getByRole('button')).toHaveCount(2);
    await expect(grid.locator('svg image')).toHaveCount(2);
    const namedFace = grid.getByRole('button', { name: 'Face 1, Maya', exact: true });
    const crop = namedFace.locator('svg');
    await expect(namedFace).toHaveCSS('border-top-width', '0px');
    await expect(crop).toHaveAttribute('preserveAspectRatio', 'xMidYMid meet');
    await expect(crop.locator('image')).toHaveAttribute('x', '0');
    const cropBounds = await crop.boundingBox();
    const nameBounds = await namedFace.getByText('Maya', { exact: true }).boundingBox();
    if (!cropBounds || !nameBounds) throw new Error('Expected the face and its label to be visible.');
    expect(nameBounds.y).toBeGreaterThanOrEqual(cropBounds.y + cropBounds.height);
    await expect(preview.getByRole('form', { name: 'Face corrections' })).toHaveCount(0);
    const newFace = grid.getByRole('button', { name: 'Face 2, ungrouped', exact: true });
    await expect(newFace).toHaveText('');
    await newFace.click();
    await expect(newFace).toHaveAttribute('aria-pressed', 'true');
    await expect(newFace).toHaveCSS('outline-style', 'none');
    const form = preview.getByRole('form', { name: 'Face corrections' });
    await expect(form).toBeVisible();
    await form.getByLabel('Group name', { exact: true }).fill('Alex');
    await form.getByRole('button', { name: 'Save face correction' }).click();
    await expect(grid.getByRole('button', { name: 'Face 2, Alex', exact: true })).toBeVisible();
    expect(state.corrections[0].change).toEqual({ case: 'groupName', value: 'Alex' });
    await form.getByRole('combobox', { name: 'Correction', exact: true }).selectOption('separate');
    await form.getByRole('button', { name: 'Save face correction' }).click();
    await expect(newFace).toBeVisible();
    await expect(form.getByLabel('Group name', { exact: true })).toHaveValue('');
    await form.getByRole('combobox', { name: 'Correction', exact: true }).selectOption('move');
    await form.getByRole('combobox', { name: 'Destination group', exact: true }).selectOption('noah');
    await form.getByRole('button', { name: 'Save face correction' }).click();
    await expect(grid.getByRole('button', { name: 'Face 2, Noah', exact: true })).toBeVisible();
    if (source === 'fullscreen') await page.screenshot({ path: testInfo.outputPath('faces.png') });
    await preview.getByRole('tab', { name: 'Details', exact: true }).click();
    await expect(preview.locator('.face-box')).toHaveCount(0);
    await expect(grid).toHaveCount(0);
    await preview.getByRole('tab', { name: 'Details', exact: true }).press('ArrowRight');
    await expect(preview.getByRole('tab', { name: 'Faces', exact: true })).toBeFocused();
    await expect(preview.locator('.face-box')).toHaveCount(2);
    if (info) {
      await preview.getByRole('button', { name: 'Close info' }).click();
      await expect(preview).toBeHidden();
    } else {
      await preview.getByRole('button', { name: 'Next file', exact: true }).click();
      await expect(page.getByRole('tab', { name: 'Details', exact: true })).toHaveAttribute('aria-selected', 'true');
    }
    await expect(page.locator('.face-box')).toHaveCount(0);
  });
}

test('uses the available thumbnail for Info on an image above the viewer size limit', async ({ page }) => {
  await fixture(page);
  const largePhoto = { ...photo, sizeBytes: 32n * 1024n * 1024n };
  await page.route('**/arcdos.files.v1.FileService/ListEntries', route =>
    route.fulfill(wire(ListEntriesResponseSchema, { entries: [largePhoto], totalEntries: 1n })));
  let contentRequests = 0;
  await page.route('**/api/files/v1/photo/content', route => {
    contentRequests += 1;
    return route.abort();
  });
  await page.goto('/files/');
  const base64 = await page.evaluate(() => {
    const canvas = document.createElement('canvas');
    canvas.width = 32;
    canvas.height = 24;
    return canvas.toDataURL('image/webp').split(',')[1];
  });
  await page.route('**/api/files/v1/photo/thumbnail', route => route.fulfill({
    contentType: 'image/webp', body: Buffer.from(base64, 'base64'),
    headers: { 'x-arcdos-source-revision': largePhoto.revision }
  }));
  await page.getByRole('button', { name: photo.name, exact: true }).click({ button: 'right' });
  await page.getByRole('menuitem', { name: 'Info', exact: true }).click();
  const info = page.getByRole('complementary', { name: photo.name });
  await expect(info.getByRole('img', { name: photo.name })).toHaveJSProperty('naturalWidth', 32);
  await expect(info.getByText('Dimensions', { exact: true })).toHaveCount(0);
  expect(contentRequests).toBe(0);
});

test('loads automatic recognition results while Faces is open and handles empty results', async ({ page }) => {
  const state = await fixture(page, true);
  await page.goto('/files/group-photo.png');
  const preview = page.getByRole('dialog', { name: photo.name });
  await preview.getByRole('tab', { name: 'Faces', exact: true }).click();
  await expect(preview.getByRole('status')).toHaveText('Face recognition is pending.');
  state.complete();
  await expect(preview.locator('.face-box')).toHaveCount(2, { timeout: 8000 });
  await preview.getByRole('button', { name: 'Next file', exact: true }).click();
  const next = page.getByRole('dialog', { name: other.name });
  await next.getByRole('tab', { name: 'Faces', exact: true }).click();
  await expect(next.getByText('No faces detected.', { exact: true })).toBeVisible();
  await expect(next.locator('.face-box')).toHaveCount(0);
});

test('hides mobile face borders when the details pane closes and reports save conflicts', async ({ page }) => {
  const state = await fixture(page);
  await page.setViewportSize({ width: 390, height: 844 });
  await page.goto('/files/group-photo.png');
  const preview = page.getByRole('dialog', { name: photo.name });
  await expect(preview.getByRole('tab', { name: 'Faces', exact: true })).toBeHidden();
  await preview.getByRole('button', { name: 'Show details', exact: true }).click();
  await preview.getByRole('tab', { name: 'Faces', exact: true }).click();
  await expect(preview.locator('.face-box')).toHaveCount(2);
  await preview.getByRole('button', { name: 'Face 1, Maya', exact: true }).click();
  const form = preview.getByRole('form', { name: 'Face corrections' });
  state.reject();
  await form.getByLabel('Group name', { exact: true }).fill('Changed name');
  await form.getByRole('button', { name: 'Save face correction' }).click();
  await expect(form.getByRole('alert')).toHaveText('The files changed. Refresh and try again.');
  await preview.getByRole('button', { name: 'Hide details', exact: true }).click();
  await expect(preview.locator('.face-box')).toHaveCount(0);
  await preview.getByRole('button', { name: 'Show details', exact: true }).click();
  await expect(preview.getByRole('tab', { name: 'Details', exact: true })).toHaveAttribute('aria-selected', 'true');
});

for (const name of ['meeting.docx', 'meeting.mp4']) {
  test(`shows saved face crops and source details for ${name}`, async ({ page }) => {
    await fixture(page);
    const thumbnail = Buffer.from(await page.evaluate(() => {
      const canvas = document.createElement('canvas');
      canvas.width = 36;
      canvas.height = 64;
      const context = canvas.getContext('2d')!;
      context.fillStyle = 'orange';
      context.fillRect(0, 0, 36, 64);
      return canvas.toDataURL('image/jpeg').split(',')[1];
    }), 'base64');
    await page.route('**/arcdos.files.v1.FileService/GetEntry', route => {
      const request = fromBinary(GetEntryRequestSchema, route.request().postDataBuffer() ?? Buffer.alloc(0));
      const entry = request.entryId === photo.entryId || request.path.at(-1) === name ? { ...photo, name } : root;
      return route.fulfill(wire(GetEntryResponseSchema, { entry }));
    });
    const sourceLabel = name.endsWith('.mp4') ? 'Video 00:00:07' : 'Image 1';
    await page.route('**/arcdos.search.v1.SearchService/GetPhotoFaces', route => route.fulfill(wire(GetPhotoFacesResponseSchema, {
      scanComplete: true, faces: [{ faceId: 'document-face', groupId: 'unassigned', left: .1, top: .1, right: .5, bottom: .5, thumbnail, sourceLabel }]
    })));
    await page.goto(`/files/${name}`);
    const preview = page.getByRole('dialog', { name });
    await preview.getByRole('tab', { name: 'Faces', exact: true }).click();
    const crop = preview.getByRole('button', { name: 'Face 1, ungrouped', exact: true });
    await expect(crop.locator('img')).toHaveJSProperty('naturalHeight', 64);
    await expect(crop.locator('img')).toHaveCSS('object-fit', 'contain');
    await expect(preview.locator('.face-box')).toHaveCount(0);
    await expect(preview.getByRole('form', { name: 'Face corrections' })).toHaveCount(0);
    await crop.click();
    await expect(preview.getByRole('form', { name: 'Face corrections' }).getByText(sourceLabel, { exact: true })).toBeVisible();
  });
}

test('explains why a visible file is outside the face scan queue', async ({ page }) => {
  await fixture(page);
  let reads = 0;
  await page.route('**/arcdos.search.v1.SearchService/GetPhotoFaces', route => {
    reads += 1;
    return route.fulfill(wire(GetPhotoFacesResponseSchema, {
      scanStatus: FaceScanStatus.OVERSIZED,
      workerStatus: FaceWorkerStatus.READY,
      maxFileBytes: 100_000_000n
    }));
  });
  await page.clock.install();
  await page.goto('/files/group-photo.png');
  const preview = page.getByRole('dialog', { name: photo.name });
  await preview.getByRole('tab', { name: 'Faces', exact: true }).click();
  await expect(preview.getByRole('status')).toHaveText('Face recognition requires files smaller than 100 MB.');
  await page.clock.runFor(12_000);
  expect(reads).toBe(1);
});
