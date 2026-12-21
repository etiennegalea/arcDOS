import { Code, ConnectError } from '@connectrpc/connect';
import { SvelteSet } from 'svelte/reactivity';
import { ChangeKind, EntryKind, type Entry, type Workspace } from '../gen/arcdos/files/v1/files_pb';
import { createFileClient, fileError, requireEntry, rpcOptions, type FileAuth, type FileClient, type WorkspaceScope } from './client';
import { endSession, getSession, type Session } from './session';
import { clearThumbnailCache } from './thumbnail-cache';

export type Section = 'files' | 'photos' | 'recent' | 'favorites' | 'trash';
export type Layout = 'list' | 'grid';
export type Sort = 'default' | 'name' | 'newest' | 'largest';
export interface Location { section: Section; folderId: string; path?: string[] }

const PAGE_SIZE = 120;
const PREFERENCES = 'arcdos.files.preferences.v1';
const MAX_RECENT = 60;
const MAX_FAVORITES = 250;
const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });

export function locationFrom(url: { pathname?: string; searchParams: Pick<URLSearchParams, 'get'> }): Location {
  const view = url.searchParams.get('view');
  if (view === 'photos' || view === 'recent' || view === 'favorites' || view === 'trash') {
    return { section: view, folderId: '' };
  }
  const suffix = /^\/files\/(.+?)\/?$/.exec(url.pathname ?? '')?.[1];
  if (suffix) {
    try { return { section: 'files', folderId: '', path: suffix.split('/').map(decodeURIComponent) }; }
    catch { return { section: 'files', folderId: '', path: [''] }; }
  }
  return { section: 'files', folderId: url.searchParams.get('folder') ?? '' };
}

export function viewEntries(entries: Entry[], filter: string, sort: Sort, section: Section): Entry[] {
  const search = filter.trim().toLocaleLowerCase();
  const filtered = search ? entries.filter((entry) => entry.name.toLocaleLowerCase().includes(search)) : entries;
  if (sort === 'default' && section === 'recent') return filtered;
  return [...filtered].sort((left, right) => {
    if (left.kind !== right.kind) return left.kind === EntryKind.DIRECTORY ? -1 : 1;
    if (sort === 'newest') {
      const seconds = compare(right.modifiedAt?.seconds ?? 0n, left.modifiedAt?.seconds ?? 0n);
      const nanos = (right.modifiedAt?.nanos ?? 0) - (left.modifiedAt?.nanos ?? 0);
      if (seconds || nanos) return seconds || nanos;
    }
    if (sort === 'largest') {
      const size = compare(right.sizeBytes, left.sizeBytes);
      if (size) return size;
    }
    return collator.compare(left.name, right.name) || collator.compare(left.entryId, right.entryId);
  });
}

function compare(a: bigint, b: bigint) {
  return a === b ? 0 : a < b ? -1 : 1;
}

export class Drive {
  client = $state.raw<FileClient | null>(null);
  session = $state.raw<Session | null>(null);
  checkingSession = $state(true);
  signingOut = $state(false);
  authError = $state('');
  location = $state.raw<Location>({ section: 'files', folderId: '' });
  entries = $state.raw<Entry[]>([]);
  folder = $state.raw<Entry | null>(null);
  openedFile = $state.raw<Entry | null>(null);
  breadcrumbs = $state.raw<Entry[]>([]);
  next = $state('');
  total = $state(0n);
  totalKnown = $state(false);
  loading = $state(false);
  loadingMore = $state(false);
  connecting = $state(false);
  error = $state('');
  moreError = $state('');
  changeNotice = $state(0);
  layout = $state<Layout>('list');
  photoLayout = $state<Layout>('grid');
  favorites = $state.raw<string[]>([]);
  recent = $state.raw<string[]>([]);

  #navigation?: AbortController;
  #authRequest?: AbortController;
  #subscription?: AbortController;
  #auth?: FileAuth;
  #scope?: WorkspaceScope;
  #preferences = PREFERENCES;
  #hiddenPreferenceIds = new SvelteSet<string>();
  onVaultLocked?: () => void;
  onVisibilityChange?: () => void;

  selectWorkspace(workspace?: Workspace) {
    const auth = this.#auth;
    if (!auth) return;
    this.clearListing();
    const id = workspace && !workspace.defaultWorkspace ? workspace.workspaceId : undefined;
    this.#scope = { id };
    this.#preferences = id ? `${PREFERENCES}.${id}` : PREFERENCES;
    this.recent = [];
    this.favorites = [];
    this.initialize();
    this.#activate(this.#createClient(auth));
  }

  refreshVaultView() {
    const auth = this.#auth;
    if (!auth) return;
    this.clearListing();
    this.#activate(this.#createClient(auth));
  }

  clearListing() {
    this.#navigation?.abort();
    this.entries = [];
    this.folder = null;
    this.openedFile = null;
    this.breadcrumbs = [];
    this.next = '';
    this.total = 0n;
    this.totalKnown = false;
    this.loading = false;
    this.loadingMore = false;
    this.error = '';
    this.moreError = '';
    this.changeNotice = 0;
  }

  initialize() {
    this.photoLayout = 'grid';
    try {
      const saved = JSON.parse(localStorage.getItem(this.#preferences) ?? 'null');
      if (!saved || typeof saved !== 'object') return;
      if (saved.layout === 'grid') this.layout = 'grid';
      this.photoLayout = saved.photoLayout === 'list' ? 'list' : 'grid';
      this.favorites = preferenceIds(saved.favorites, MAX_FAVORITES);
      this.recent = preferenceIds(saved.recent, MAX_RECENT);
    } catch {
      // A browser can block storage. The workspace still works for this visit.
    }
  }

  setLayout(layout: Layout) {
    if (this.location.section === 'photos') this.photoLayout = layout;
    else this.layout = layout;
    this.#save();
  }

  toggleFavorite(entry: Entry) {
    if (entry.trashed) return;
    this.#trackPreferenceVisibility(entry);
    this.favorites = this.favorites.includes(entry.entryId)
      ? this.favorites.filter((id) => id !== entry.entryId)
      : [entry.entryId, ...this.favorites].slice(0, MAX_FAVORITES);
    this.#save();
  }

  remember(entry: Entry) {
    if (entry.kind !== EntryKind.FILE || entry.trashed) return;
    this.#trackPreferenceVisibility(entry);
    this.recent = [entry.entryId, ...this.recent.filter((id) => id !== entry.entryId)].slice(0, MAX_RECENT);
    this.#save();
  }

  #trackPreferenceVisibility(entry: Entry) {
    if (entry.hidden) this.#hiddenPreferenceIds.add(entry.entryId);
    else this.#hiddenPreferenceIds.delete(entry.entryId);
  }

  updatePreferenceVisibility(entries: Entry[], hidden: boolean) {
    for (const entry of entries) this.#trackPreferenceVisibility({ ...entry, hidden });
    this.#save();
  }

  #save() {
    try {
      localStorage.setItem(this.#preferences, JSON.stringify({
        layout: this.layout,
        photoLayout: this.photoLayout,
        favorites: this.favorites.filter((id) => !this.#hiddenPreferenceIds.has(id)),
        recent: this.recent.filter((id) => !this.#hiddenPreferenceIds.has(id))
      }));
    } catch {
      // Preferences are optional when storage is disabled.
    }
  }

  async loadSession() {
    this.#authRequest?.abort();
    const request = new AbortController();
    this.#authRequest = request;
    this.checkingSession = true;
    this.authError = '';
    try {
      const session = await getSession(request.signal);
      if (request.signal.aborted) return;
      this.session = session;
      if (session.mode === 'cloudflare' && session.user) {
        this.#activate(this.#createClient({ mode: 'cloudflare' }));
      } else if (session.mode === 'oidc' && session.user) {
        this.#activate(this.#createClient({ mode: 'oidc', csrf: session.csrf }));
      } else if (session.mode === 'disabled' && session.filesEnabled) {
        this.#activate(this.#createClient({ mode: 'disabled' }));
      }
    } catch {
      if (!request.signal.aborted) this.authError = 'Could not check your session. Try again.';
    } finally {
      if (!request.signal.aborted) this.checkingSession = false;
    }
  }

  async connect(token: string): Promise<boolean> {
    if (this.session?.mode !== 'development') return false;
    this.#authRequest?.abort();
    const request = new AbortController();
    this.#authRequest = request;
    this.connecting = true;
    this.authError = '';
    try {
      const client = this.#createClient({ mode: 'development', token });
      requireEntry((await client.files.getEntry({}, rpcOptions(request.signal))).entry);
      if (request.signal.aborted) return false;
      this.#activate(client);
      return true;
    } catch (error) {
      if (!request.signal.aborted) {
        this.authError = ConnectError.from(error).code === Code.Unauthenticated
          ? 'The development token was rejected. Check the token and try again.'
          : fileError(error);
      }
      return false;
    } finally {
      if (!request.signal.aborted) this.connecting = false;
    }
  }

  async signOut(vaultConfigured: boolean | undefined, onSignedOut: () => void) {
    if (this.signingOut) return;
    const session = this.session;
    this.signingOut = true;
    this.authError = '';
    try {
      if (session?.mode === 'oidc' && session.user) {
        await endSession(session.csrf);
        this.session = { mode: 'oidc' };
      } else {
        const api = this.client?.workspaces;
        if (api && (vaultConfigured ?? (await api.listWorkspaces({}, rpcOptions())).secureWorkspaceEnabled)) {
          await api.lockWorkspace({}, rpcOptions());
        }
      }
      this.disconnect();
      await clearThumbnailCache();
      onSignedOut();
      if (session?.mode === 'cloudflare') window.location.assign('/cdn-cgi/access/logout');
    } catch (error) {
      if (ConnectError.from(error).code === Code.Unauthenticated && !this.client) {
        onSignedOut();
        if (session?.mode === 'cloudflare') window.location.assign('/cdn-cgi/access/logout');
      } else {
        this.authError = 'Could not sign out. Try again.';
      }
    } finally {
      this.signingOut = false;
    }
  }

  #createClient(auth: FileAuth): FileClient {
    this.#auth = auth;
    const client = createFileClient(window.location.origin, auth, (vaultLocked) => {
      if (this.client !== client) return;
      if (vaultLocked) { this.onVaultLocked?.(); return; }
      this.disconnect();
      void clearThumbnailCache();
      if (auth.mode === 'cloudflare' || auth.mode === 'oidc') {
        this.session = auth.mode === 'oidc' ? { mode: 'oidc' } : { mode: 'cloudflare' };
        this.authError = 'Your session ended. Sign in to continue.';
      } else {
        this.authError = 'The development token was rejected. Check the token and try again.';
      }
    }, this.#scope);
    return client;
  }

  #activate(client: FileClient) {
    if (!this.#scope) {
      this.#scope = {};
      this.initialize();
    }
    this.client = client;
    this.#watch(client);
  }

  disconnect() {
    this.#auth = undefined;
    this.#scope = undefined;
    this.#preferences = PREFERENCES;
    this.#hiddenPreferenceIds.clear();
    this.favorites = [];
    this.recent = [];
    this.#authRequest?.abort();
    this.#subscription?.abort();
    this.client = null;
    this.clearListing();
    this.authError = '';
    this.checkingSession = false;
    this.connecting = false;
    this.signingOut = false;
  }

  async open(location: Location, refresh = false) {
    const client = this.client;
    if (!client) return;
    const previousPath = this.location.path;
    const newPath = location.path;
    const siblingPath = !refresh && this.openedFile && this.folder && previousPath && newPath
      && previousPath.length === newPath.length
      && previousPath.slice(0, -1).every((part, index) => part === newPath[index]);
    const currentFolder = siblingPath ? this.folder : null;
    this.#navigation?.abort();
    const request = new AbortController();
    this.#navigation = request;
    this.location = currentFolder ? { ...location, folderId: this.location.folderId } : location;
    this.loading = true;
    this.loadingMore = false;
    this.error = '';
    this.moreError = '';
    this.changeNotice = 0;
    if (!refresh && !currentFolder) {
      this.entries = [];
      this.folder = null;
      this.openedFile = null;
      this.breadcrumbs = [];
      this.next = '';
      this.total = 0n;
      this.totalKnown = false;
    }
    const options = rpcOptions(request.signal);
    try {
      if (location.section === 'files') {
        const opened = location.path ? await resolvePath(client, location.path, request.signal) : null;
        const file = opened?.kind === EntryKind.FILE ? opened : null;
        if (request.signal.aborted) return;
        // The authorized file can start loading while the containing folder loads.
        this.openedFile = file;
        if (file && !refresh) this.remember(file);
        if (file && file.parentId === currentFolder?.entryId) {
          this.entries = this.entries.map((entry) => entry.entryId === file.entryId ? file : entry);
          return;
        }
        const folderId = file?.parentId ?? opened?.entryId ?? location.folderId;
        const [trail, page] = await Promise.all([
          getTrail(client, folderId, request.signal),
          client.files.listEntries({ parentId: folderId, pageSize: PAGE_SIZE }, options)
        ]);
        if (request.signal.aborted) return;
        this.location = { ...location, folderId: trail.length > 1 ? folderId : '' };
        this.folder = trail[trail.length - 1];
        this.breadcrumbs = trail;
        this.entries = page.entries;
        this.next = page.nextPageToken;
        this.total = page.totalEntries ?? BigInt(page.entries.length);
        this.totalKnown = page.totalEntries !== undefined || !page.nextPageToken;
      } else if (location.section === 'trash') {
        const page = await client.files.listTrash({ pageSize: PAGE_SIZE }, options);
        if (request.signal.aborted) return;
        this.entries = page.entries;
        this.next = page.nextPageToken;
        this.total = page.totalEntries ?? BigInt(page.entries.length);
        this.totalKnown = page.totalEntries !== undefined || !page.nextPageToken;
      } else if (location.section === 'photos') {
        const trail = await getTrail(client, '', request.signal);
        if (!request.signal.aborted) {
          this.folder = trail[trail.length - 1];
          this.breadcrumbs = trail;
        }
      } else {
        const ids = location.section === 'favorites' ? this.favorites : this.recent;
        const entries = await getKnownEntries(client, ids, request.signal);
        if (request.signal.aborted) return;
        this.entries = entries;
        this.next = '';
        this.total = BigInt(entries.length);
        this.totalKnown = true;
      }
    } catch (error) {
      if (!request.signal.aborted) this.error = fileError(error);
    } finally {
      if (!request.signal.aborted) this.loading = false;
    }
  }

  refresh() {
    return this.open(this.location, true);
  }

  async pathFor(entry: Entry, signal: AbortSignal): Promise<string[]> {
    const client = this.client;
    if (!client || entry.trashed) throw new Error('This item is no longer available.');
    const index = this.breadcrumbs.findIndex((folder) => folder.entryId === entry.entryId);
    if (index >= 0) return this.breadcrumbs.slice(1, index + 1).map((folder) => folder.name);
    const trail = this.folder?.entryId === entry.parentId
      ? this.breadcrumbs
      : await getTrail(client, entry.parentId, signal);
    return [...trail.slice(1).map((folder) => folder.name), entry.name];
  }

  async loadMore() {
    const client = this.client;
    const navigation = this.#navigation;
    const token = this.next;
    if (!client || !navigation || !token || this.loading || this.loadingMore) return;
    this.moreError = '';
    this.loadingMore = true;
    const options = rpcOptions(navigation.signal);
    try {
      const page = this.location.section === 'trash'
        ? await client.files.listTrash({ pageSize: PAGE_SIZE, pageToken: token }, options)
        : await client.files.listEntries({
          parentId: this.location.folderId, pageSize: PAGE_SIZE, pageToken: token
        }, options);
      if (navigation.signal.aborted) return;
      if (page.nextPageToken === token) throw new Error('The server returned the same page cursor.');
      this.entries = [...this.entries, ...page.entries];
      this.next = page.nextPageToken;
      this.total = page.totalEntries ?? BigInt(this.entries.length);
      this.totalKnown = page.totalEntries !== undefined || !page.nextPageToken;
    } catch (error) {
      if (!navigation.signal.aborted) this.moreError = fileError(error);
    } finally {
      if (!navigation.signal.aborted) this.loadingMore = false;
    }
  }

  #watch(client: FileClient) {
    this.#subscription?.abort();
    const controller = new AbortController();
    this.#subscription = controller;
    const { signal } = controller;
    let sequence = 0n;
    let caughtUp = false;
    let timer: number;

    const poll = async () => {
      if (signal.aborted) return;
      let delay = 4000;
      try {
        if (document.visibilityState === 'visible') {
          const result = await client.files.listChanges({ afterSequence: sequence, pageSize: 500 }, rpcOptions(signal));
          if (signal.aborted) return;
          const fullPage = result.changes.length === 500;
          if (result.nextSequence < sequence || (fullPage && result.nextSequence === sequence)) {
            throw new Error('The server returned a change cursor that did not advance.');
          }
          const liveChanges = caughtUp && result.changes.length > 0;
          if (liveChanges && result.changes.some((change) => change.kind === ChangeKind.VISIBILITY_CHANGED)) {
            this.onVisibilityChange?.();
          } else if (liveChanges || (!caughtUp && !fullPage)) {
            const folder = this.folder;
            const location = this.location;
            if (!folder || location.section !== 'files') {
              if (liveChanges) this.changeNotice += 1;
            } else {
              let changed = false;
              try {
                const response = await client.files.getEntry({ entryId: folder.entryId }, rpcOptions(signal));
                changed = response.entry?.revision !== folder.revision;
              } catch (error) {
                const code = ConnectError.from(error).code;
                if (code !== Code.NotFound && code !== Code.Aborted) throw error;
                changed = true;
              }
              if (changed && !signal.aborted && this.folder === folder && this.location === location) {
                this.changeNotice += 1;
              }
            }
          }
          if (!signal.aborted) {
            sequence = result.nextSequence;
            caughtUp ||= !fullPage;
            if (fullPage) delay = 0;
          }
        }
      } catch {
        // Keep the last acknowledged sequence so a failed poll can catch up.
      } finally {
        if (!signal.aborted) timer = window.setTimeout(poll, delay);
      }
    };
    signal.addEventListener('abort', () => window.clearTimeout(timer), { once: true });
    void poll();
  }
}

async function resolvePath(client: FileClient, path: string[], signal: AbortSignal): Promise<Entry> {
  const options = rpcOptions(signal);
  try {
    return requireEntry((await client.files.getEntry({ path }, options)).entry);
  } catch (error) {
    const legacyId = path.length === 1 && /^[a-f\d]{8}(?:-[a-f\d]{4}){3}-[a-f\d]{12}$/i.test(path[0]);
    if (!legacyId || ConnectError.from(error).code !== Code.NotFound) throw error;
    const entry = requireEntry((await client.files.getEntry({ entryId: path[0] }, options)).entry);
    if (entry.trashed || entry.kind !== EntryKind.DIRECTORY) throw error;
    return entry;
  }
}

async function getTrail(client: FileClient, id: string, signal: AbortSignal): Promise<Entry[]> {
  const trail: Entry[] = [];
  let next = id;
  while (trail.length < 64) {
    const entry = requireEntry((await client.files.getEntry({ entryId: next }, rpcOptions(signal))).entry);
    if (trail.some((parent) => parent.entryId === entry.entryId) || entry.trashed || entry.kind !== EntryKind.DIRECTORY) {
      throw new Error('This folder is no longer available.');
    }
    trail.unshift(entry);
    if (!entry.parentId) return trail;
    next = entry.parentId;
  }
  throw new Error('The folder path is too deep to display.');
}

async function getKnownEntries(client: FileClient, ids: string[], signal: AbortSignal): Promise<Entry[]> {
  const entries: Entry[] = [];
  for (let offset = 0; offset < ids.length; offset += 8) {
    const batch = await Promise.all(ids.slice(offset, offset + 8).map(async (entryId) => {
      try {
        return (await client.files.getEntry({ entryId }, rpcOptions(signal))).entry;
      } catch (error) {
        const code = ConnectError.from(error).code;
        if (code === Code.NotFound || code === Code.Aborted) return undefined;
        throw error;
      }
    }));
    entries.push(...batch.filter((entry): entry is Entry => entry !== undefined && !entry.trashed));
  }
  return entries;
}

function preferenceIds(value: unknown, limit: number): string[] {
  return Array.isArray(value)
    ? Array.from(new Set(value.filter((id): id is string => typeof id === 'string' && id.length > 0 && id.length <= 128))).slice(0, limit)
    : [];
}
