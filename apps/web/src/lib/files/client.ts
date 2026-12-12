import { Code, ConnectError, createClient, type Client } from '@connectrpc/connect';
import { createConnectTransport } from '@connectrpc/connect-web';
import { FileService, ReplacementRequiredSchema, TransferService, WorkspaceService, type Entry } from '../gen/arcdos/files/v1/files_pb';
import { SearchService } from '../gen/arcdos/search/v1/search_pb';

export interface FileClient {
  workspaces: Client<typeof WorkspaceService>;
  files: Client<typeof FileService>;
  transfers: Client<typeof TransferService>;
  search: Client<typeof SearchService>;
  saveThumbnail(entry: Entry, image: Blob, signal: AbortSignal): Promise<Response>;
  thumbnail(id: string, signal: AbortSignal): Promise<Response>;
  forWorkspace(id: string): FileClient;
  content(id: string, options?: RequestInit): Promise<Response>;
  patch(id: string, bytes: Blob, offset: number, signal: AbortSignal): Promise<Response>;
}

export type FileAuth =
  | { mode: 'development'; token: string }
  | { mode: 'cloudflare' }
  | { mode: 'oidc'; csrf: string }
  | { mode: 'disabled' };

export interface WorkspaceScope { id?: string }

// Module state identifies this tab independently of authentication and workspace.
const transferClient = typeof window === 'undefined' ? undefined
  : Array.from(crypto.getRandomValues(new Uint8Array(16)), (byte) => byte.toString(16).padStart(2, '0')).join('');

export const vaultChannelName = 'arcdos-vault-session';

export function createFileClient(origin: string, auth: FileAuth, onUnauthenticated: (vaultLocked?: boolean) => void, scope?: WorkspaceScope): FileClient {
  const options: RequestInit = { credentials: 'same-origin', mode: 'same-origin', cache: 'no-store', redirect: 'error' };
  const prefix = scope?.id ? `/_workspaces/${encodeURIComponent(scope.id)}` : '';
  function makeTransport(baseUrl: string) { return createConnectTransport({
    baseUrl,
    useBinaryFormat: true,
    interceptors: [(next) => async (request) => {
      authenticate(request.header, true);
      try {
        return await next(request);
      } catch (error) {
        const failure = ConnectError.from(error);
        if (failure.code === Code.Unauthenticated) onUnauthenticated(failure.rawMessage.toLowerCase() === 'vault is locked');
        throw error;
      }
    }],
    fetch: (request, init) => fetch(request, { ...init, ...options })
  }); }
  const transport = makeTransport(origin + prefix);
  const management = prefix ? makeTransport(origin) : transport;

  function authenticate(headers: Headers, csrf: boolean) {
    headers.delete('Authorization');
    headers.delete('X-CSRF-Token');
    headers.set('X-Requested-With', 'XMLHttpRequest');
    if (transferClient) headers.set('X-ArcDOS-Transfer-Client', transferClient);
    if (auth.mode === 'development') headers.set('Authorization', `Bearer ${auth.token}`);
    else if (csrf && auth.mode === 'oidc') headers.set('X-CSRF-Token', auth.csrf);
    else if (csrf) headers.set('X-ArcDOS-Request', '1');
  }

  async function fetchFile(path: string, init: RequestInit = {}) {
    const headers = new Headers(init.headers);
    const method = init.method?.toUpperCase() ?? 'GET';
    authenticate(headers, method !== 'GET' && method !== 'HEAD');
    const response = await fetch(new URL(prefix + path, origin), { ...init, ...options, headers });
    if (response.status === 401) onUnauthenticated(response.headers.get('x-arcdos-vault-locked') === '1');
    return response;
  }

  const client: FileClient = {
    workspaces: createClient(WorkspaceService, management),
    files: createClient(FileService, transport),
    transfers: createClient(TransferService, transport),
    search: createClient(SearchService, transport),
    forWorkspace: (id) => (scope?.id ?? '') === id
      ? client : createFileClient(origin, auth, onUnauthenticated, { id }),
    saveThumbnail: (entry, image, signal) => fetchFile(`/api/files/v1/${encodeURIComponent(entry.entryId)}/thumbnail`, {
      method: 'PUT',
      headers: { 'Content-Type': 'image/webp', 'If-Match': contentTag(entry.revision) },
      body: image,
      signal
    }),
    thumbnail: (id, signal) => fetchFile(`/api/files/v1/${encodeURIComponent(id)}/thumbnail`, { signal }),
    content: (id, options) => fetchFile(`/api/files/v1/${encodeURIComponent(id)}/content`, options),
    patch: (id, bytes, offset, signal) => fetchFile(`/api/files/v1/uploads/${encodeURIComponent(id)}`, {
      method: 'PATCH',
      headers: { 'Content-Type': 'application/octet-stream', 'Upload-Offset': String(offset) },
      body: bytes,
      signal
    })
  };
  return client;
}

function contentTag(revision: string) {
  return `"${Array.from(new TextEncoder().encode(revision), (byte) => byte.toString(16).padStart(2, '0')).join('')}"`;
}

export const rpcOptions = (signal?: AbortSignal) => ({ signal, timeoutMs: 12_000 });

export async function withReplacement<T>(
  operation: (revisions: string[]) => Promise<T>, signal: AbortSignal
): Promise<T> {
  try {
    return await operation([]);
  } catch (error) {
    signal.throwIfAborted();
    const failure = ConnectError.from(error);
    const files = failure.findDetails(ReplacementRequiredSchema)[0]?.files;
    if (failure.code !== Code.AlreadyExists || !files?.length) throw error;
    const list = files.map(({ path }) => path).join('\n');
    const question = files.length === 1 ? 'Replace this file?' : `Replace these ${files.length} files?`;
    if (!window.confirm(`${question}\n\n${list}\n\nThe previous versions will move to the rubbish bin.`)) {
      throw new ConnectError('Replacement cancelled.', Code.Canceled);
    }
    return operation(files.map(({ revision }) => revision));
  }
}

export function requireEntry(entry: Entry | undefined): Entry {
  if (!entry) throw new Error('The server returned no file metadata.');
  return entry;
}

export function fileError(error: unknown): string {
  const failure = ConnectError.from(error);
  switch (failure.code) {
    case Code.Aborted:
      return 'The files changed. Refresh and try again.';
    case Code.AlreadyExists:
      return 'An item with that name already exists.';
    case Code.Unauthenticated:
      return 'Sign in to continue.';
    case Code.Unavailable:
    case Code.DeadlineExceeded:
      return 'The file service did not respond. Try again.';
    default:
      return failure.rawMessage || 'The file operation failed.';
  }
}
