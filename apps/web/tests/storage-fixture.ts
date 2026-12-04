import { create, toBinary } from '@bufbuild/protobuf';
import type { Page } from '@playwright/test';
import { ListWorkspacesResponseSchema } from '../src/lib/gen/arcdos/files/v1/files_pb';

export async function mockStorageDiscovery(page: Page) {
  await page.route('**/arcdos.files.v1.WorkspaceService/ListWorkspaces', route => route.fulfill({
    contentType: 'application/proto',
    body: Buffer.from(toBinary(ListWorkspacesResponseSchema, create(ListWorkspacesResponseSchema)))
  }));
}
