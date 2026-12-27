<script lang="ts">
  import { Code, ConnectError } from '@connectrpc/connect';
  import { goto } from '$app/navigation';
  import { resolve } from '$app/paths';
  import { page } from '$app/state';
  import { onMount, untrack, type Snippet } from 'svelte';
  import { SvelteSet } from 'svelte/reactivity';
  import ThemeControl from '../ThemeControl.svelte';
  import { EntryKind, type ActiveTransfer, type Entry, type Workspace } from '../gen/arcdos/files/v1/files_pb';
  import { fileError, requireEntry, rpcOptions, vaultChannelName, withReplacement, type FileClient } from './client';
  import BrandMark from './BrandMark.svelte';
  import { Drive, locationFrom, viewEntries, type Section, type Sort } from './drive.svelte';
  import Entries from './Entries.svelte';
  import EntryMenu, { type CanvasMenuTarget, type EntryAction, type EntryMenuTarget } from './EntryMenu.svelte';
  import Icon from './Icon.svelte';
  import IndexingStatus from './IndexingStatus.svelte';
  import LoadingSpinner from './LoadingSpinner.svelte';
  import MobileOptions from './MobileOptions.svelte';
  import PaneResize from './PaneResize.svelte';
  import { photoDays, type PhotoEntry } from './photo-layout';
  import PhotosGallery, { type PhotoGalleryView, type PhotoSection, type PhotoVisibility } from './PhotosGallery.svelte';
  import Preview from './Preview.svelte';
  import { isTxtFile } from './preview';
  import SearchDialog from './SearchDialog.svelte';
  import { cachedThumbnail, gifPreference, type GifPlayback } from './thumbnail-frame';
  import { clearThumbnailCache } from './thumbnail-cache';
  import Settings from './Settings.svelte';
  import StorageBreakdown from './StorageBreakdown.svelte';
  import TransferPanel from './TransferPanel.svelte';
  import VaultToggle from './VaultToggle.svelte';
  import WorkspaceStatus from './WorkspaceStatus.svelte';
  import WorkspaceStorage from './WorkspaceStorage.svelte';
  import WorkspaceToast from './WorkspaceToast.svelte';
  import { createTransferQueue, isActiveTransfer, type TransferCounts, type TransferJob } from './transfers';

  const drive = new Drive();
  const sidebarPreference = 'arcdos.sidebar-condensed';
  const previewPreference = 'arcdos.preview-width';
  const openingPreference = 'arcdos.open-with-one-click';
  const videoHoverPreference = 'arcdos.video-hover-preview';
  const minPreviewWidth = 224;
  const maxPreviewWidth = 640;
  const minFileListWidth = 240;
  const visibilityBatchSize = 500;
  const sections = [
    { id: 'files', label: 'My files', icon: 'folder' },
    { id: 'photos', label: 'Photos', icon: 'image' },
    { id: 'recent', label: 'Recent', icon: 'clock' },
    { id: 'favorites', label: 'Favorites', icon: 'star' },
    { id: 'trash', label: 'Rubbish bin', icon: 'trash' }
  ] as const;

  type Clipboard = { mode: 'move' | 'copy'; entries: Entry[] };
  type Dialog = { kind: 'create-folder' | 'create-file' } | { kind: 'rename'; entry: Entry }
    | { kind: 'trash'; entries: Entry[] } | { kind: 'clean-trash'; selection?: Entry[] };

  let token = $state('');
  let filter = $state('');
  let searchOpen = $state(false);
  let initialQuery = $state('');
  let entryMenu = $state.raw<EntryMenuTarget | CanvasMenuTarget>();
  let sidebarCondensed = $state(false);
  let sidebarActualWidth = $state(0);
  let sidebar = $state<HTMLElement>();
  let mobileSidebarOpen = $state(false);
  let previewWidth = $state<number>();
  let previewActualWidth = $state(0);
  let windowWidth = $state(0);
  let semanticEnabled = $state(true);
  let sort = $state<Sort>('default');
  let photoSort = $state<Sort>('default');
  let photoVisibility = $state<PhotoVisibility>('all');
  const photoSections = [
    { id: 'people', label: 'People', icon: 'person' },
    { id: 'pets', label: 'Pets', icon: 'paw' }
  ] as const;
  const photoSection = $derived(photoSections.find((item) => item.id === page.url.searchParams.get('photos')));
  let selected = $state.raw<ReadonlySet<string>>(new Set());
  let selectionAnchor = '';
  let clipboard = $state.raw<Clipboard | null>(null);
  let preview = $state.raw<Entry | null>(null);
  let infoPath = $state('');
  let openedPhoto = $state.raw<Entry | null>(null);
  let dialog = $state.raw<Dialog | null>(null);
  let binTargets = $state.raw<Pick<Entry, 'entryId' | 'revision'>[] | null>(null);
  const trashTargets = $derived(dialog?.kind === 'clean-trash' ? dialog.selection ?? binTargets : null);
  let dialogElement = $state<HTMLDialogElement>();
  let dialogName = $state('');
  let dialogError = $state('');
  let operationBusy = $state(false);
  let indexingBusy = $state(false);
  let photosBusy = $state(false);
  let searchBusy = $state(false);
  let previewBusy = $state(false);
  let openedFileBusy = $state(false);
  let notice = $state.raw<{ message: string; warning: boolean }>();
  let fileInput = $state<HTMLInputElement>();
  let jobs = $state.raw<readonly TransferJob[]>([]);
  let transferCounts = $state.raw<TransferCounts>({ completed: 0, total: 0 });
  let activeWorkspace = $state.raw<Workspace | undefined>();
  let spaces = $state.raw<Workspace[]>([]);
  let storageDisk = $state.raw<{ disk: Workspace; sharing: Workspace[] }>();
  let settingsOpen = $state(false);
  let openWithOneClick = $state<boolean>();
  let gifPlayback = $state<GifPlayback>('hover');
  let videoHoverPreview = $state(true);
  let mobileSelecting = $state(false);
  let remoteTransfers = $state.raw<ActiveTransfer[]>([]);
  let vaultEnabled = $state<boolean>();
  let vaultUnlocked = $state(false);
  let vaultChannel: BroadcastChannel | undefined;
  let photosGallery = $state<ReturnType<typeof PhotosGallery>>();
  let photoEntries = $state.raw<PhotoEntry[]>([]);
  let activeOperation: AbortController | undefined;
  let navigation: AbortController | undefined;

  const queue = createTransferQueue((items, counts) => {
    jobs = items;
    transferCounts = counts;
  }, (entry) => {
    drive.remember(entry);
    if (drive.folder?.entryId === entry.parentId || section === 'recent' || section === 'photos') void refreshView();
  });

  const transferWorkspaces = $derived(spaces.filter((space) => !space.defaultWorkspace).map((space) => space.workspaceId).join(','));

  const section = $derived(drive.location.section);
  const photoModal = $derived(section === 'photos' && openedPhoto !== null);
  const compact = $derived(windowWidth > 0 && windowWidth <= 630);
  const condensed = $derived(sidebarCondensed && !compact);
  const processing = $derived(drive.loading || drive.loadingMore || operationBusy || indexingBusy
    || jobs.some(isActiveTransfer) || (section === 'photos' && photosBusy)
    || (searchOpen && searchBusy)
    || (preview !== null && !photoModal && previewBusy) || (drive.openedFile !== null && openedFileBusy));
  const account = $derived(drive.session && 'user' in drive.session ? drive.session.user : undefined);
  const heading = $derived(section === 'files'
    ? drive.folder?.name || activeWorkspace?.name || 'My files'
    : (section === 'photos' ? photoSection?.label : undefined) ?? sections.find((item) => item.id === section)?.label ?? 'My files');
  const favorites = $derived(new Set(drive.favorites));
  const listing = $derived(section === 'photos' ? photoEntries.map(({ entry }) => entry) : drive.entries);
  const photoDates = $derived(new Map(photoEntries.map(({ entry, date }) => [entry.entryId, date])));
  const layout = $derived(section === 'photos' ? drive.photoLayout : drive.layout);
  const viewSort = $derived(section === 'photos' ? photoSort : sort);
  const lookup = $derived(new Map(listing.map((entry) => [entry.entryId, entry])));
  const entries = $derived.by(() => {
    const sorted = viewEntries(
      section === 'favorites' ? listing.filter((entry) => favorites.has(entry.entryId)) : listing,
      filter, section === 'photos' && viewSort === 'default' ? 'newest' : viewSort, section
    );
    if (section !== 'photos') return sorted;
    return sorted.map((entry) => ({ entry, day: photoDates.get(entry.entryId)?.getTime() ?? -Infinity }))
      .sort((left, right) => left.day === right.day ? 0 : right.day - left.day)
      .map(({ entry }) => entry);
  });
  const galleryDays = $derived(section === 'photos' ? photoDays(entries, photoDates) : undefined);
  const selection = $derived([...selected].map((id) => lookup.get(id)).filter((entry): entry is Entry => Boolean(entry)));
  const contextSelection = $derived(entryMenu?.entry && selected.has(entryMenu.entry.entryId) ? selection : undefined);
  const canSetHidden = $derived(vaultUnlocked && !operationBusy && !drive.folder?.hidden);
  const canHideCurrentDirectory = $derived(canSetHidden && section === 'files' && drive.location.folderId !== '');
  const canHideSelection = $derived(canSetHidden && selection.some((entry) => !entry.hidden));
  const canUnhideSelection = $derived(canSetHidden && selection.some((entry) => entry.hidden));
  const allowsDestination = $derived(section === 'files' || section === 'photos');
  const writable = $derived(allowsDestination && drive.folder !== null && !operationBusy);
  const canCreateEntries = $derived(writable && (section !== 'photos' || !photoSection));
  const dialogTitle = $derived(dialog?.kind === 'create-folder' ? 'New folder'
    : dialog?.kind === 'create-file' ? 'Create file'
    : dialog?.kind === 'rename' ? 'Rename item' : dialog?.kind === 'clean-trash' ? (dialog.selection ? 'Delete permanently?' : 'Clean trash?') : 'Move to trash');
  const pageOptions = $derived(section === 'photos' ? 'Newest day first' : section === 'recent' ? 'Recently opened' : 'Name A–Z');
  const previewMaximum = $derived(Math.min(maxPreviewWidth,
    Math.max(minPreviewWidth, windowWidth - sidebarActualWidth - minFileListWidth)));

  $effect(() => {
    const item = preview;
    infoPath = '';
    if (!item || item.trashed || section === 'photos' || !drive.client) return;
    const request = new AbortController();
    void drive.pathFor(item, request.signal).then((names) => {
      if (!request.signal.aborted) infoPath = names.join(' / ');
    }).catch(() => { /* The entry's other details are still available. */ });
    return () => request.abort();
  });

  onMount(() => {
    try { sidebarCondensed = localStorage.getItem(sidebarPreference) === 'true'; }
    catch { /* Storage is optional for layout preferences. */ }
    try {
      const saved = localStorage.getItem(gifPreference);
      if (saved === 'always' || saved === 'off') gifPlayback = saved;
    } catch { /* Playback still works without browser storage. */ }
    try { videoHoverPreview = localStorage.getItem(videoHoverPreference) !== 'false'; }
    catch { /* The default remains active without browser storage. */ }
    try { openWithOneClick = readOpeningPreference(localStorage.getItem(openingPreference)); }
    catch { /* Opening preferences are optional. */ }
    previewWidth = readPaneWidth(previewPreference, minPreviewWidth, maxPreviewWidth);
    if (typeof BroadcastChannel === 'function') vaultChannel = new BroadcastChannel(vaultChannelName);
    drive.onVaultLocked = () => changeVaultAccess(false);
    drive.onVisibilityChange = () => {
      void clearThumbnailCache();
      if (vaultUnlocked) {
        void drive.refresh();
        photosGallery?.refresh();
      } else {
        clearWorkspace();
        drive.clearListing();
        photosGallery?.refresh();
        void drive.refresh();
      }
    };
    drive.initialize();
    void drive.loadSession();
    return () => {
      drive.onVaultLocked = undefined;
      drive.onVisibilityChange = undefined;
      vaultChannel?.close();
      drive.disconnect();
      clearWorkspace();
    };
  });

  $effect(() => {
    const client = drive.client;
    const scope = transferWorkspaces;
    remoteTransfers = [];
    if (!client) return;
    const clients = ['', ...scope.split(',').filter(Boolean)].map((id) => client.forWorkspace(id));
    const request = new AbortController();
    let pending = false;
    let timer: ReturnType<typeof setTimeout>;
    async function poll() {
      if (document.hidden || pending || request.signal.aborted) return;
      clearTimeout(timer);
      pending = true;
      const results = await Promise.allSettled(clients.map(({ transfers }) =>
        transfers.listActiveTransfers({}, { ...rpcOptions(request.signal), timeoutMs: 5000 })));
      pending = false;
      if (request.signal.aborted) return;
      remoteTransfers = results.flatMap((result) => result.status === 'fulfilled' ? result.value.transfers : []);
      timer = setTimeout(poll, 3000);
    }
    void poll();
    document.addEventListener('visibilitychange', poll);
    return () => {
      request.abort();
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', poll);
    };
  });

  $effect(() => {
    if (!drive.client) {
      untrack(() => {
        clearWorkspace();
        activeWorkspace = undefined;
        spaces = [];
        photoVisibility = 'all';
        settingsOpen = false;
        vaultEnabled = undefined;
        vaultUnlocked = false;
      });
      return;
    }
    const url = page.shallow?.url ?? page.url;
    const workspaceId = url.searchParams.get('workspace') ?? '';
    if ((workspaceId && workspaceId !== activeWorkspace?.workspaceId)
      || (!workspaceId && activeWorkspace && !activeWorkspace.defaultWorkspace)) {
      untrack(() => {
        clearWorkspace();
        drive.clearListing();
      });
      return;
    }
    untrack(() => {
      clearSelection();
      mobileSelecting = false;
      filter = '';
      searchOpen = false;
      entryMenu = undefined;
      closePreview();
      photoEntries = [];
      notice = undefined;
      void drive.open(locationFrom(url));
    });
  });

  $effect(() => {
    if (dialog && dialogElement && !dialogElement.open) dialogElement.showModal();
  });

  $effect(() => {
    const client = drive.client;
    if (dialog?.kind !== 'clean-trash' || !client) return;
    if (section !== 'trash') { dialog = null; return; }
    if (dialog.selection) return;
    const request = new AbortController();
    binTargets = null;
    void (async () => {
      const items: Pick<Entry, 'entryId' | 'revision'>[] = [];
      let pageToken = '';
      do {
        const batch = await client.files.listTrash({ pageSize: 500, pageToken }, rpcOptions(request.signal));
        if (request.signal.aborted) return;
        items.push(...batch.entries.map(({ entryId, revision }) => ({ entryId, revision })));
        pageToken = batch.nextPageToken;
      } while (pageToken);
      binTargets = items;
    })().catch((error) => { if (!request.signal.aborted) dialogError = fileError(error); });
    return () => { request.abort(); binTargets = null; };
  });

  async function connect(event: SubmitEvent) {
    event.preventDefault();
    const value = token.trim();
    if (!value || drive.connecting) return;
    if (await drive.connect(value)) token = '';
  }

  function clearWorkspace() {
    navigation?.abort();
    activeOperation?.abort();
    activeOperation = undefined;
    queue.dispose();
    clearSelection();
    mobileSelecting = false;
    token = '';
    filter = '';
    searchOpen = false;
    entryMenu = undefined;
    clipboard = null;
    storageDisk = undefined;
    closePreview();
    photoEntries = [];
    dialog = null;
    dialogName = '';
    dialogError = '';
    operationBusy = false;
    notice = undefined;
  }

  function notify(message: string, warning = false) {
    notice = { message, warning };
  }

  async function chooseWorkspace(workspace: Workspace, updateUrl = true) {
    if (updateUrl) closeSidebar();
    if (activeWorkspace?.workspaceId === workspace.workspaceId) return;
    clearWorkspace();
    activeWorkspace = workspace;
    drive.selectWorkspace(workspace);
    if (updateUrl) await navigateToPath('files', []);
  }

  function readVaultStatus(enabled: boolean, unlocked: boolean) {
    if (vaultEnabled === undefined) {
      vaultEnabled = enabled;
      vaultUnlocked = enabled && unlocked;
    } else {
      vaultEnabled = enabled;
      changeVaultAccess(enabled && unlocked);
    }
  }

  function changeVaultAccess(unlocked: boolean) {
    if (vaultUnlocked === unlocked) return;
    const hiddenLocation = !unlocked && (drive.folder?.hidden || drive.openedFile?.hidden);
    const safePath = hiddenLocation
      ? drive.breadcrumbs.slice(1).filter((entry) => !entry.hidden).map((entry) => entry.name)
      : undefined;
    clearWorkspace();
    vaultUnlocked = unlocked;
    drive.refreshVaultView();
    if (safePath) void navigateToPath('files', safePath, true).catch((error) => notify(fileError(error), true));
  }

  function publishVaultChange(unlocked: boolean) {
    changeVaultAccess(unlocked);
    vaultChannel?.postMessage(null);
  }

  function setGifPlayback(value: GifPlayback) {
    gifPlayback = value;
    try { localStorage.setItem(gifPreference, value); }
    catch { /* The preference remains active in this tab. */ }
  }

  function setVideoHoverPreview(value: boolean) {
    videoHoverPreview = value;
    try { localStorage.setItem(videoHoverPreference, String(value)); }
    catch { /* The preference remains active in this tab. */ }
  }

  function readOpeningPreference(value: string | null) {
    return value === 'true' ? true : value === 'false' ? false : undefined;
  }

  function setOpenWithOneClick(value: boolean) {
    openWithOneClick = value;
    try { localStorage.setItem(openingPreference, String(value)); }
    catch { /* The preference remains active in this tab. */ }
  }

  function syncPreferences(event: StorageEvent) {
    if (event.key === videoHoverPreference) videoHoverPreview = event.newValue !== 'false';
    if (event.key === openingPreference) openWithOneClick = readOpeningPreference(event.newValue);
    if (event.key === gifPreference) {
      gifPlayback = event.newValue === 'always' || event.newValue === 'off' ? event.newValue : 'hover';
    }
    if (event.key === 'arcdos.theme') {
      if (event.newValue === 'light' || event.newValue === 'dark') document.documentElement.dataset.theme = event.newValue;
      else delete document.documentElement.dataset.theme;
    }
  }

  function showStorage(disk: Workspace, sharing: Workspace[]) {
    closeSidebar();
    storageDisk = { disk, sharing };
  }

  function signOut() {
    void drive.signOut(vaultEnabled, () => vaultChannel?.postMessage(null));
  }

  async function navigateToPath(destination: Section, names: string[], replaceState = false, photoView?: PhotoSection) {
    const path = names.length
      ? resolve('/files/[...path]', { path: names.map(encodeURIComponent).join('/') })
      : resolve('files/');
    const url = new URL(path, window.location.origin);
    if (destination !== 'files') url.searchParams.set('view', destination);
    if (destination === 'photos' && photoView) url.searchParams.set('photos', photoView);
    if (activeWorkspace && !activeWorkspace.defaultWorkspace) url.searchParams.set('workspace', activeWorkspace.workspaceId);
    // Both path branches use resolve() above; only query parameters change here.
    // eslint-disable-next-line svelte/no-navigation-without-resolve
    if (url.pathname !== page.url.pathname || url.search !== page.url.search) await goto(url, { replaceState });
  }

  function navigatePhotos(view: PhotoSection) {
    closeSidebar();
    closePreview();
    clearSelection();
    void navigateToPath('photos', [], false, view).catch((error) => notify(fileError(error), true));
  }

  async function navigate(destination: Section, entry?: Entry, replaceState = false) {
    closeSidebar();
    searchOpen = false;
    entryMenu = undefined;
    navigation?.abort();
    const request = new AbortController();
    navigation = request;
    try {
      const names = destination === 'files' && entry ? await drive.pathFor(entry, request.signal) : [];
      if (request.signal.aborted) return;
      await navigateToPath(destination, names, replaceState);
    } catch (error) {
      if (!request.signal.aborted) notify(fileError(error), true);
    }
  }

  function openEntry(entry: Entry) {
    if (entry.trashed) {
      notify('Restore the item to open it.', true);
    } else {
      void navigate('files', entry);
    }
  }

  function closeSidebar() {
    if (sidebar?.matches(':popover-open')) sidebar.hidePopover();
  }

  function toggleSidebar() {
    sidebarCondensed = !sidebarCondensed;
    try { localStorage.setItem(sidebarPreference, String(sidebarCondensed)); }
    catch { /* The new layout still applies to the current page. */ }
  }

  function launchSearch(query = '') {
    if (section === 'photos' && !photoSection) photosGallery?.focusSearch();
    else {
      entryMenu = undefined;
      initialQuery = query;
      searchOpen = true;
    }
  }

  function inspectEntry(entry: Entry) {
    preview = entry;
  }

  function closePreview() {
    preview = null;
    openedPhoto = null;
  }

  function previewNavigation(entry: Entry | null, opened: boolean) {
    if (!entry || entry.kind !== EntryKind.FILE) return {};
    const siblings = entries.filter((item) => item.kind === EntryKind.FILE);
    const index = siblings.findIndex((item) => item.entryId === entry.entryId);
    const canPage = section !== 'photos' && !!drive.next && !drive.loading && !drive.loadingMore && !drive.moreError;
    return {
      previous: index > 0 || (index < 0 && canPage) ? () => void advancePreview(entry, -1, opened) : undefined,
      next: (index >= 0 && index < siblings.length - 1) || canPage ? () => void advancePreview(entry, 1, opened) : undefined
    };
  }

  const photoNavigation = $derived(previewNavigation(openedPhoto, false));
  const fileNavigation = $derived(previewNavigation(drive.openedFile, true));

  async function advancePreview(entry: Entry, offset: number, opened: boolean) {
    const current = () => opened ? drive.openedFile?.entryId : openedPhoto?.entryId;
    while (current() === entry.entryId) {
      const siblings = entries.filter((item) => item.kind === EntryKind.FILE);
      const index = siblings.findIndex((item) => item.entryId === entry.entryId);
      const next = index >= 0 ? siblings[index + offset] : undefined;
      if (next) {
        if (opened) await navigate('files', next, true);
        else openCanvasEntry(next);
        return;
      }
      if (section === 'photos' || !drive.next || drive.loadingMore || drive.moreError || (index >= 0 && offset < 0)) return;
      const page = drive.next;
      await drive.loadMore();
      if (page === drive.next) return;
    }
  }

  async function saveText(entry: Entry, text: string, signal: AbortSignal) {
    const client = drive.client;
    if (!client) return;
    try {
      const updated = requireEntry((await client.files.saveText({
        entryId: entry.entryId, expectedRevision: entry.revision, text
      }, rpcOptions(signal))).entry);
      if (signal.aborted || drive.client !== client) return;
      if (preview?.entryId === entry.entryId) preview = updated;
      drive.remember(updated);
      await refreshView();
    } catch (error) {
      throw new Error(fileError(error), { cause: error });
    }
  }

  function closeOpenedFile() {
    const path = drive.location.path;
    if (path) void navigateToPath('files', path.slice(0, -1), true).catch((error) => notify(fileError(error), true));
  }

  function openCanvasEntry(entry: Entry) {
    if (section !== 'photos' || entry.kind !== EntryKind.FILE || entry.trashed) {
      openEntry(entry);
      return;
    }
    drive.remember(entry);
    preview = null;
    openedPhoto = entry;
  }

  async function openContainingFolder() {
    const entry = openedPhoto ?? preview;
    const client = drive.client;
    if (!entry || !client) return;
    try {
      const { entry: parent } = await client.files.getEntry({ entryId: entry.parentId }, rpcOptions());
      if (client === drive.client && entry === (openedPhoto ?? preview) && parent) await navigate('files', parent);
    } catch (error) {
      if (client === drive.client && entry === (openedPhoto ?? preview)) notify(fileError(error), true);
    }
  }

  function refreshView() {
    if (section === 'photos') photosGallery?.refresh();
    return drive.refresh();
  }

  function setSort(value: Sort) {
    if (section === 'photos') photoSort = value;
    else sort = value;
  }

  function openCanvasMenu(target: CanvasMenuTarget) {
    if (canCreateEntries) entryMenu = target;
  }

  function bodyContextMenu(event: MouseEvent & { currentTarget: HTMLDivElement }) {
    if (!canCreateEntries || event.defaultPrevented) return;
    event.preventDefault();
    openCanvasMenu({ anchor: event.currentTarget, point: { x: event.clientX, y: event.clientY } });
  }

  function confirmTrashSelection(targets: Entry[]) {
    if (section === 'trash' && !operationBusy && targets.length && targets.every((item) => item.trashed)) {
      pickDialog({ kind: 'clean-trash', selection: targets });
    }
  }

  function runEntryAction(action: EntryAction, entry: Entry, items?: Entry[]) {
    entryMenu = undefined;
    searchOpen = false;
    if (action === 'info') inspectEntry(entry);
    else if (action === 'favorite') drive.toggleFavorite(entry);
    else if (action === 'cut' || action === 'copy') stash(action === 'cut' ? 'move' : 'copy', items ?? [entry]);
    else if (action === 'hide' || action === 'unhide') void setHidden(items ?? [entry], action === 'hide');
    else if (action === 'indexing' || action === 'face-matching') void setProcessing(entry, action);
    else if (action === 'delete-permanently') confirmTrashSelection(items ?? [entry]);
    else if (!entry.trashed && !operationBusy) {
      pickDialog(action === 'rename' ? { kind: 'rename', entry } : { kind: 'trash', entries: [entry] });
    }
  }

  function readPaneWidth(preference: string, minimum: number, maximum: number) {
    try {
      const saved = Number(localStorage.getItem(preference));
      if (saved >= minimum && saved <= maximum) return saved;
    } catch { /* Storage is optional for layout preferences. */ }
  }

  function savePaneWidth(preference: string, width: number) {
    try {
      localStorage.setItem(preference, String(width));
    } catch { /* The new width still applies to the current page. */ }
  }

  function clearSelection() {
    selected = new Set();
    selectionAnchor = '';
  }

  function selectEntry(entry: Entry, event: MouseEvent | KeyboardEvent) {
    const next = new SvelteSet(selected);
    const anchor = event.shiftKey ? entries.findIndex((item) => item.entryId === selectionAnchor) : -1;
    if (anchor >= 0) {
      const index = entries.findIndex((item) => item.entryId === entry.entryId);
      const start = Math.min(index, anchor);
      const end = Math.max(index, anchor);
      for (const item of entries.slice(start, end + 1)) next.add(item.entryId);
    } else {
      if (next.has(entry.entryId)) next.delete(entry.entryId);
      else next.add(entry.entryId);
      selectionAnchor = entry.entryId;
    }
    selected = next;
  }

  function pickDialog(next: Dialog) {
    dialogName = next.kind === 'rename' ? next.entry.name : '';
    dialogError = '';
    dialog = next;
  }

  async function runOperation(
    work: (client: FileClient, signal: AbortSignal) => Promise<void>, success: string
  ) {
    const client = drive.client;
    if (!client || operationBusy) return false;
    const operation = new AbortController();
    activeOperation = operation;
    operationBusy = true;
    notice = undefined;
    dialogError = '';
    try {
      await work(client, operation.signal);
      if (operation.signal.aborted) return false;
      notify(success);
      clearSelection();
      if (section === 'photos') closePreview();
      await refreshView();
      return true;
    } catch (error) {
      if (!operation.signal.aborted) {
        if (dialog) dialogError = fileError(error);
        else notify(fileError(error), true);
        await refreshView();
      }
      return false;
    } finally {
      if (!operation.signal.aborted) operationBusy = false;
    }
  }

  async function setHidden(entries: Entry[], hidden: boolean) {
    if (!vaultUnlocked) return;
    const items = entries.filter((entry) => entry.hidden !== hidden && !entry.trashed);
    if (!items.length) return;
    const done = await runOperation(async (client, signal) => {
      for (let offset = 0; offset < items.length; offset += visibilityBatchSize) {
        const batch = items.slice(offset, offset + visibilityBatchSize);
        try {
          await client.files.setEntriesHidden({ entryIds: batch.map((entry) => entry.entryId), hidden }, rpcOptions(signal));
          signal.throwIfAborted();
          if (hidden) await clearThumbnailCache();
          drive.updatePreferenceVisibility(batch, hidden);
        } catch (error) {
          if (offset) throw new Error(`Visibility changed for ${offset} of ${items.length} items. ${fileError(error)}`, { cause: error });
          throw error;
        }
      }
    }, hidden ? 'Hidden while the vault is locked.' : 'Visible while the vault is locked.');
    if (done) preview = null;
  }

  async function setProcessing(entry: Entry, action: 'indexing' | 'face-matching') {
    const disabled = action === 'indexing' ? !entry.indexingDisabled : !entry.faceMatchingDisabled;
    const label = action === 'indexing' ? 'Indexing' : 'Face matching';
    await runOperation(async (client, signal) => {
      const updated = requireEntry((await client.files.setProcessingOptions({
        entryId: entry.entryId, expectedRevision: entry.revision,
        indexingDisabled: action === 'indexing' ? disabled : undefined,
        faceMatchingDisabled: action === 'face-matching' ? disabled : undefined
      }, rpcOptions(signal))).entry);
      signal.throwIfAborted();
      if (preview?.entryId === updated.entryId) preview = updated;
      if (drive.openedFile?.entryId === updated.entryId) drive.openedFile = updated;
    }, disabled ? `${label} paused. Existing results are kept.` : `${label} enabled.`);
  }

  async function cleanTrash() {
    const targets = trashTargets;
    if (section !== 'trash' || !targets?.length) return;
    let removed = 0;
    let firstError = '';
    const done = await runOperation(async (client, signal) => {
      for (const { entryId, revision } of targets) {
        try {
          await client.files.deleteTrashEntry({ entryId, expectedRevision: revision }, rpcOptions(signal));
          removed++;
        } catch (error) {
          firstError ||= fileError(error);
          const code = ConnectError.from(error).code;
          if (code !== Code.NotFound && code !== Code.Aborted && code !== Code.FailedPrecondition) break;
        }
      }
      if (firstError) throw new Error(`${removed} of ${targets.length} items permanently deleted. ${firstError}`);
    }, dialog?.kind === 'clean-trash' && dialog.selection ? 'Selection permanently deleted.' : 'Trash cleaned.');
    if (done || removed > 0) {
      if (!done && dialogError) notify(dialogError, true);
      dialog = null;
    }
  }

  async function submitDialog(event: SubmitEvent) {
    event.preventDefault();
    const active = dialog;
    if (!active || operationBusy) return;
    if (active.kind === 'clean-trash') { await cleanTrash(); return; }
    if ((active.kind === 'create-file' || active.kind === 'create-folder') && !canCreateEntries) return;
    const name = dialogName;
    const parent = drive.folder;
    if (active.kind !== 'trash' && (!name.trim() || name === '.' || name === '..'
      || name.includes('/') || name.includes('\\') || name.includes('\0'))) {
      dialogError = 'Enter a single file or folder name.';
      return;
    }
    if (active.kind === 'create-file') {
      if (!drive.client || !parent) return;
      queue.createFile(drive.client, name, parent.entryId);
      dialog = null;
      return;
    }
    let changed = 0;
    const done = await runOperation(async (client, signal) => {
      if (active.kind === 'create-folder' && parent) {
        await client.files.createDirectory({
          parentId: parent.entryId, name, expectedParentRevision: parent.revision
        }, rpcOptions(signal));
      } else if (active.kind === 'rename') {
        const entry = active.entry;
        const destination = parent?.entryId === entry.parentId
          ? parent : await getParent(client, entry.parentId, signal);
        await withReplacement((replaceRevisions) => client.files.moveEntry({
          entryId: entry.entryId, expectedRevision: entry.revision, name,
          destinationParentId: destination.entryId, expectedParentRevision: destination.revision,
          replaceRevisions
        }, rpcOptions(signal)), signal);
      } else if (active.kind === 'trash') {
        for (const entry of active.entries) {
          try {
            await client.files.trashEntry({
              entryId: entry.entryId, expectedRevision: entry.revision
            }, rpcOptions(signal));
            changed += 1;
          } catch (error) {
            if (changed) throw new Error(`${changed} of ${active.entries.length} moved to trash. ${fileError(error)}`, { cause: error });
            throw error;
          }
        }
      }
    }, active.kind === 'create-folder' ? 'Folder created.' : active.kind === 'rename' ? 'Item renamed.' : 'Moved to trash.');
    if (done || changed > 0) {
      if (!done && dialogError) notify(dialogError, true);
      dialog = null;
    }
  }

  function getParent(client: FileClient, entryId: string, signal: AbortSignal) {
    return client.files.getEntry({ entryId }, rpcOptions(signal)).then((response) => requireEntry(response.entry));
  }

  function stash(mode: Clipboard['mode'], entries = selection) {
    const items = entries.filter((entry) => !entry.trashed && (mode !== 'copy' || entry.kind === EntryKind.FILE));
    if (!items.length) return;
    clipboard = { mode, entries: items };
    notify(`${items.length} ${items.length === 1 ? 'item' : 'items'} ready to ${mode}. Open a destination folder and choose Paste.`);
  }

  async function place(items: Entry[], destination: Entry, mode: Clipboard['mode']) {
    if (destination.kind !== EntryKind.DIRECTORY || destination.trashed) return;
    const completed = new SvelteSet<string>();
    await runOperation(async (client, signal) => {
      for (const item of items) {
        if (item.entryId === destination.entryId) continue;
        try {
          const parent = await getParent(client, destination.entryId, signal);
          const request = {
            entryId: item.entryId, expectedRevision: item.revision, name: item.name,
            destinationParentId: parent.entryId, expectedParentRevision: parent.revision
          };
          if (mode === 'move') {
            await withReplacement((replaceRevisions) => client.files.moveEntry({
              ...request, replaceRevisions
            }, rpcOptions(signal)), signal);
          } else {
            await withReplacement(([replaceRevision]) => client.files.copyEntry({
              ...request, replaceRevision
            }, rpcOptions(signal)), signal);
          }
          completed.add(item.entryId);
        } catch (error) {
          if (completed.size) throw new Error(`${completed.size} of ${items.length} finished. ${fileError(error)}`, { cause: error });
          throw error;
        }
      }
    }, mode === 'move' ? 'Items moved.' : 'Items copied.');
    return completed;
  }

  async function paste() {
    const current = clipboard;
    if (!current || !drive.folder || !writable) return;
    const done = await place(current.entries, drive.folder, current.mode);
    if (done && clipboard === current && current.mode === 'move') {
      const remaining = current.entries.filter((entry) => !done.has(entry.entryId));
      clipboard = remaining.length ? { mode: current.mode, entries: remaining } : null;
    }
  }

  function restore() {
    const items = selection;
    void runOperation(async (client, signal) => {
      let count = 0;
      for (const item of items) {
        try {
          await withReplacement((replaceRevisions) => client.files.restoreEntry({
            entryId: item.entryId, expectedRevision: item.revision, replaceRevisions
          }, rpcOptions(signal)), signal);
          count += 1;
        } catch (error) {
          if (count) throw new Error(`${count} of ${items.length} restored. ${fileError(error)}`, { cause: error });
          throw error;
        }
      }
    }, 'Items restored.');
  }

  function dropMove(target: Entry, ids: string[]) {
    const items = ids.map((id) => lookup.get(id)).filter((entry): entry is Entry => !!entry && entry.entryId !== target.entryId);
    if (writable && items.length) void place(items, target, 'move');
  }

  function upload(files: File[], target = drive.folder) {
    if (writable && drive.client && target && files.length) queue.upload(drive.client, files, target.entryId);
  }

  function uploadSelected(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    if (input.files) upload(Array.from(input.files));
    input.value = '';
  }

  function download(entry: Entry) {
    if (drive.client && entry.kind === EntryKind.FILE && !entry.trashed) {
      drive.remember(entry);
      queue.download(drive.client, entry);
    }
  }

  const thumbnails = $derived.by(() => {
    const client = drive.client;
    return client ? (entry: Entry, signal: AbortSignal) => cachedThumbnail(entry, client, signal) : undefined;
  });

  function shortcuts(event: KeyboardEvent) {
    if (!drive.client || drive.openedFile || photoModal || settingsOpen || storageDisk || dialog || entryMenu || operationBusy || event.defaultPrevented || event.repeat) return;
    if (event.key === 'Escape' && document.querySelector(':popover-open')) return;
    const command = event.ctrlKey || event.metaKey;
    if (command && event.key.toLowerCase() === 'k') {
      event.preventDefault();
      launchSearch();
      return;
    }
    if (searchOpen || (preview && event.key === 'Escape')) return;
    const target = event.target;
    if (target instanceof HTMLElement && target.closest('.preview')) return;
    const dayToggle = target instanceof HTMLInputElement && target.hasAttribute('data-select-photo-day');
    if (target instanceof HTMLElement && (target.isContentEditable
      || (!dayToggle && target.closest('input, textarea, select, [role="textbox"]')))) return;
    const first = selection[0];
    const key = event.key.toLowerCase();
    if (key === 'escape') clearSelection();
    else if (command && key === 'a') {
      event.preventDefault();
      selected = new Set(entries.map((entry) => entry.entryId));
    } else if (command && key === 'c' && first && !first.trashed) {
      event.preventDefault();
      stash('copy');
    } else if (command && key === 'x' && first && !first.trashed) {
      event.preventDefault();
      stash('move');
    } else if (command && key === 'v' && clipboard && writable) {
      event.preventDefault();
      void paste();
    } else if (key === 'f2' && first && selection.length === 1 && !first.trashed) {
      event.preventDefault();
      pickDialog({ kind: 'rename', entry: first });
    } else if (key === 'delete' && first && !first.trashed) {
      event.preventDefault();
      pickDialog({ kind: 'trash', entries: selection });
    } else if (key === ' ' && !(compact && mobileSelecting) && first?.kind === EntryKind.FILE && selection.length === 1
      && !dayToggle && !(target instanceof HTMLButtonElement)) {
      event.preventDefault();
      openCanvasEntry(first);
    }
  }
</script>

<svelte:head>
  <title>Files · ArcDOS</title>
  <meta name="description" content="Browse and manage your shared ArcDOS files." />
</svelte:head>
<svelte:window onstorage={syncPreferences} onkeydown={shortcuts} bind:innerWidth={windowWidth} />

<div class="arc-workspace" class:drive-condensed={condensed}
  style:--drive-preview-width={previewWidth === undefined ? undefined : `${previewWidth}px`}>
  {#if !drive.client}
    <main class="drive-gate">
      <svelte:element this={'arcdos-flow'} class="drive-gate-lights" aria-hidden="true" />
      <section class="drive-connect" aria-labelledby="connect-title">
        <div class="drive-connect-header">
          <div class="drive-brand"><BrandMark busy={drive.checkingSession || drive.connecting} /> ArcDOS</div>
          <ThemeControl />
        </div>
        <div class="drive-connect-title">
          <span class="drive-eyebrow">Private workspace</span>
          <h1 id="connect-title">Connect to your files</h1>
          {#if drive.checkingSession}
            <p role="status">Checking your session…</p>
          {:else if drive.session?.mode === 'cloudflare'}
            <p>Continue through Cloudflare Access to sign in to this workspace.</p>
          {:else if drive.session?.mode === 'oidc'}
            <p>Sign in to your ArcDOS account.</p>
          {:else if drive.session?.mode === 'development'}
            <p>Enter the development access token for this ArcDOS server.</p>
          {:else if drive.session?.mode === 'disabled'}
            <p>The server has file access disabled.</p>
          {/if}
        </div>
        {#if drive.authError}<p class="drive-gate-error" role="alert">{drive.authError}</p>{/if}
        {#if !drive.checkingSession}
          {#if drive.session?.mode === 'cloudflare'}
            <form action="/files/" method="get" data-sveltekit-reload>
              <button class="drive-primary" type="submit">Sign in with Cloudflare Access</button>
            </form>
          {:else if drive.session?.mode === 'oidc'}
            <form action="/auth/login" method="get" data-sveltekit-reload>
              <button class="drive-primary" type="submit">Sign in with Keycloak</button>
            </form>
          {:else if drive.session?.mode === 'development'}
            <form onsubmit={connect}>
              <label for="drive-token">Development token</label>
              <input id="drive-token" type="password" bind:value={token} autocomplete="off" required disabled={drive.connecting} />
              <button class="drive-primary" type="submit" disabled={drive.connecting || !token.trim()}>
                {drive.connecting ? 'Connecting…' : 'Connect'}
              </button>
            </form>
          {:else if !drive.session}
            <button class="drive-primary" type="button" onclick={() => drive.loadSession()}>Check session again</button>
          {/if}
        {/if}
        <WorkspaceStatus />
      </section>
    </main>
  {:else}
    {#snippet workspacePreferences(client: FileClient)}
      <ThemeControl />
      <button class="drive-search-launch" type="button" aria-label="Settings" title="Settings" aria-haspopup="dialog"
        onclick={() => { closeSidebar(); settingsOpen = true; }}><Icon name="settings" size={18} /></button>
      {#if vaultEnabled}
        <VaultToggle {client} unlocked={vaultUnlocked} onChange={publishVaultChange}
          onError={(message) => notify(message, true)} />
      {/if}
    {/snippet}
    <aside class="drive-sidebar" id="drive-sidebar" popover={compact ? 'auto' : undefined}
      bind:this={sidebar} bind:offsetWidth={sidebarActualWidth}
      ontoggle={(event) => { mobileSidebarOpen = event.newState === 'open'; }}>
      <div class="drive-sidebar-heading">
        {#if compact}
          <div class="drive-brand"><BrandMark busy={mobileSidebarOpen && processing} /> ArcDOS</div>
          <button class="drive-search-launch drive-mobile-control" type="button" aria-label="Close workspace menu"
            popovertarget="drive-sidebar" popovertargetaction="hide"><Icon name="close" size={18} /></button>
        {:else}
          {@const toggleLabel = condensed ? 'Expand sidebar' : 'Condense sidebar'}
          <button class="drive-brand drive-sidebar-toggle" type="button" aria-label={toggleLabel} title={toggleLabel}
            aria-expanded={!condensed} aria-controls="drive-sidebar-details" onclick={toggleSidebar}>
            <BrandMark busy={processing} />
            <span class="drive-sidebar-wordmark">ArcDOS</span>
            <span class="drive-sidebar-toggle-icon"><Icon name={condensed ? 'chevron-right' : 'chevron-left'} size={15} /></span>
          </button>
        {/if}
      </div>
      <span class="drive-eyebrow drive-sidebar-label">Workspace</span>
      <nav aria-label="Workspace">
        {#each sections as item (item.id)}
          <button type="button" class:drive-current={section === item.id && (item.id !== 'photos' || !photoSection)}
            aria-current={section === item.id && (item.id !== 'photos' || !photoSection) ? 'page' : undefined}
            aria-label={item.label} title={condensed ? item.label : undefined}
            onclick={() => navigate(item.id)}>
            <Icon name={item.icon} size={17} />
            <span>{item.label}</span>
          </button>
          {#if item.id === 'photos' && section === 'photos'}
            <div class="drive-photo-submenu" role="group" aria-label="Photos submenu">
              {#each photoSections as view (view.id)}
                <button type="button" class:drive-current={photoSection?.id === view.id}
                  aria-current={photoSection?.id === view.id ? 'page' : undefined}
                  aria-label={view.label} title={condensed ? view.label : undefined} onclick={() => navigatePhotos(view.id)}>
                  <Icon name={view.icon} size={16} /><span>{view.label}</span>
                </button>
              {/each}
            </div>
          {/if}
        {/each}
      </nav>
      <div id="drive-sidebar-details" class="drive-sidebar-details" hidden={condensed}>
        <WorkspaceStorage client={drive.client} selectedId={activeWorkspace?.workspaceId}
          onSelect={chooseWorkspace} onVaultStatus={readVaultStatus} onSpaces={(value) => { spaces = value; }} onDisk={showStorage} />
        {#if compact}<div class="drive-sidebar-controls">{@render workspacePreferences(drive.client)}</div>{/if}
        <div class="drive-sidebar-foot">
          {#if account}
            <span class="drive-account" title={account.name}>{account.name}</span>
            {#if drive.session?.mode === 'cloudflare'}<span>Cloudflare Access</span>{/if}
          {:else}
            <span>{drive.session?.mode === 'disabled' ? 'Authentication disabled' : 'Development session'}</span>
          {/if}
          <WorkspaceStatus />
          {#if drive.session?.mode !== 'disabled'}
            <button type="button" disabled={drive.signingOut} onclick={signOut}>
              {drive.signingOut ? 'Signing out…' : account ? 'Sign out' : 'Disconnect'}
            </button>
          {/if}
        </div>
      </div>
    </aside>

    <main class="drive-main" aria-busy={drive.loading}>
      {#snippet workspaceHeader(client: FileClient, photoControls?: Snippet)}
      <header class="drive-top" class:drive-top-photos={Boolean(photoControls)}>
        <button class="drive-search-launch drive-mobile-control" type="button" aria-label="Workspace menu"
          title="Workspace menu" popovertarget="drive-sidebar"><Icon name="menu" size={20} /></button>
        <nav class="drive-crumbs" aria-label="Breadcrumb">
          {#if section === 'files' && drive.breadcrumbs.length}
            {#each drive.breadcrumbs as crumb, index (crumb.entryId)}
              {#if index > 0}<Icon name="chevron-right" size={13} />{/if}
              {#if index === drive.breadcrumbs.length - 1}
                <span aria-current="page">{crumb.name || 'My files'}</span>
              {:else}
                <button type="button" onclick={() => navigate('files', index ? crumb : undefined)}>{crumb.name || 'My files'}</button>
              {/if}
            {/each}
          {:else if photoControls}
            <h1 class="drive-photo-title" aria-current="page">{heading}</h1>
          {:else}
            <span aria-current="page">{heading}</span>
          {/if}
        </nav>
        {#if photoControls}
          {@render photoControls()}
        {:else}
          <label class="drive-header-search">
            <Icon name="search" size={17} />
            <input type="search" aria-label="Search workspace" placeholder="Search" maxlength="256"
              title="Search files (Ctrl or Cmd + K)" aria-haspopup="dialog"
              onclick={() => launchSearch()}
              onkeydown={(event) => { if (event.key === 'Enter' && !event.isComposing) launchSearch(); }}
              oninput={(event) => {
                if (event instanceof InputEvent && event.isComposing) return;
                launchSearch(event.currentTarget.value);
                event.currentTarget.value = '';
              }} />
          </label>
        {/if}
        {#if (jobs.length || remoteTransfers.length) && !(photoControls && compact)}
          <TransferPanel {jobs} {remoteTransfers} counts={transferCounts} onCancel={queue.cancel} onRetry={queue.retry} onDismiss={queue.dismiss} />
        {/if}
        {#if !compact}{@render workspacePreferences(client)}{/if}
      </header>
      {/snippet}

      {#snippet workspaceBody(client: FileClient, photos?: PhotoGalleryView)}
      {@render workspaceHeader(client, photos?.controls)}
      <div class="drive-body" role="group" aria-label="Drive contents" tabindex="-1" oncontextmenu={bodyContextMenu}
        style:--drive-preview-limit={`${previewMaximum}px`}>
      <div class="drive-content">
        {#if drive.authError}<p class="drive-gate-error" role="alert">{drive.authError}</p>{/if}
        {#if allowsDestination}
          <input type="file" multiple hidden bind:this={fileInput} onchange={uploadSelected} />
        {/if}
        {#snippet creationControls()}
          <div class="drive-create">
            {#if compact}
              <button class="drive-select-mode" type="button" aria-pressed={mobileSelecting}
                onclick={() => { mobileSelecting = !mobileSelecting; }}>Select</button>
            {/if}
            {#if allowsDestination}
              <button class="drive-primary" type="button" disabled={!writable}
                aria-label="Upload" title={photos ? 'Upload to the workspace root' : 'Upload'} onclick={() => fileInput?.click()}>
                <Icon name="upload" size={16} /> <span>Upload</span>
              </button>
            {/if}
            <button class="drive-search-launch drive-mobile-control" class:drive-options-active={Boolean(filter.trim()) || Boolean(clipboard && allowsDestination) || selection.length > 0}
              type="button" aria-label="File options" title="File options"
              popovertarget="drive-file-options"><Icon name="settings" size={19} /></button>
          </div>
        {/snippet}
        {#snippet selectionControl()}
          <button class="drive-selection" type="button" onclick={clearSelection} title="Clear selection">{selection.length} selected <Icon name="close" size={13} /></button>
        {/snippet}
        {#if !photos}
          <div class="drive-heading">
            <div>
              <span class="drive-eyebrow">{section === 'files' ? 'Shared storage' : 'Workspace'}</span>
              <h1>{heading}</h1>
            </div>
            {@render creationControls()}
          </div>
        {/if}

        {#if section === 'trash'}
          <div class="drive-bin-notice">
            <span>Items are permanently deleted after 30 days.</span>
            <div class="drive-file-actions" role="group" aria-label="Rubbish bin actions">
              <button type="button" class="drive-primary drive-danger" disabled={operationBusy || !selection.length}
                title="Permanently delete selected items" onclick={() => confirmTrashSelection(selection)}>
                <Icon name="trash" size={16} /> Delete permanently
              </button>
              <button type="button" disabled={operationBusy || drive.loading || !drive.entries.length}
                onclick={() => pickDialog({ kind: 'clean-trash' })}>Clean trash</button>
            </div>
          </div>
        {/if}
        <div class="drive-subheader" class:drive-photo-subheader={Boolean(photos)}>
        {#if photos && compact}
          {#if selection.length}<div class="drive-file-actions">{@render selectionControl()}</div>{/if}
          {@render creationControls()}
          {#if jobs.length || remoteTransfers.length}
            <TransferPanel {jobs} {remoteTransfers} counts={transferCounts} onCancel={queue.cancel} onRetry={queue.retry} onDismiss={queue.dismiss} />
          {/if}
        {/if}
        <MobileOptions id="drive-file-options" label="File options" showTrigger={false}>
        <div class="drive-toolbar">
          <div class="drive-file-actions" aria-label="File actions">
            {#if selection.length}
              {#if !photos || !compact}{@render selectionControl()}{/if}
              {#if section === 'trash'}
                <button type="button" onclick={restore} disabled={operationBusy}>Restore</button>
              {:else}
                {#if selection.length === 1}
                  <button type="button" disabled={operationBusy} onclick={() => pickDialog({ kind: 'rename', entry: selection[0] })}>Rename</button>
                  {#if selection[0].kind === EntryKind.FILE}
                    <button type="button" onclick={() => download(selection[0])}>Download</button>
                  {/if}
                {/if}
                {#if canHideSelection}
                  <button type="button" onclick={() => setHidden(selection, true)}>Hide</button>
                {/if}
                {#if canUnhideSelection}
                  <button type="button" onclick={() => setHidden(selection, false)}>Unhide</button>
                {/if}
                <button type="button" disabled={operationBusy || !selection.some((entry) => entry.kind === EntryKind.FILE)} onclick={() => stash('copy')}>Copy</button>
                <button type="button" disabled={operationBusy} onclick={() => stash('move')}>Cut</button>
                <button type="button" disabled={operationBusy} onclick={() => pickDialog({ kind: 'trash', entries: selection })}>Trash</button>
              {/if}
            {:else if !photos}
              <span class="drive-loaded">{listing.length} {listing.length === 1 ? 'item' : 'items'}{drive.next ? ' loaded' : ''}</span>
            {/if}
            {#if clipboard && allowsDestination}
              <button type="button" disabled={!writable} title={photos ? 'Paste into the workspace root' : undefined} onclick={paste}>Paste</button>
            {/if}
          </div>
          <div class="drive-display">
            {#if !photos}
              <div class="drive-filter drive-folder-filter">
                <Icon name="filter" size={15} />
                <input type="search" bind:value={filter} aria-label="Filter files" placeholder="Filter files" />
              </div>
            {/if}
            <label class="drive-sort">
              <span class="drive-sr-only">Sort files</span>
              <select value={viewSort} aria-label="Sort files" onchange={(event) => setSort(event.currentTarget.value as Sort)}>
                <option value="default">{pageOptions}</option>
                {#if photos || section === 'recent'}<option value="name">Name A–Z</option>{/if}
                {#if !photos}<option value="newest">Newest first</option>{/if}
                <option value="largest">Largest first</option>
              </select>
            </label>
            <div class="drive-view-toggle" role="group" aria-label="Layout">
              <button type="button" aria-label="List view" aria-pressed={layout === 'list'} onclick={() => drive.setLayout('list')}><Icon name="list" size={17} /></button>
              <button type="button" aria-label="Grid view" aria-pressed={layout === 'grid'} onclick={() => drive.setLayout('grid')}><Icon name="grid" size={17} /></button>
            </div>
            <button class="drive-icon-button" type="button" aria-label="Refresh" title="Refresh" disabled={drive.loading} onclick={refreshView}><Icon name="refresh" size={17} /></button>
            {#if photos && !compact}{@render creationControls()}{/if}
          </div>
        </div>
        </MobileOptions>
        </div>

        {#snippet canvas()}
        <div class="drive-entries">
          {#if !photos && drive.loading && !listing.length}
            <div class="drive-placeholder"><LoadingSpinner label="Loading files" /></div>
          {:else}
            <Entries {entries} view={layout} {selected} {favorites} photoDays={photos ? galleryDays : undefined}
              canSelectDays={photos?.canSelectDays} listLabel={photos ? 'Photos' : undefined}
              resetKey={`${section}/${drive.location.folderId}/${viewSort}/${filter}/${photos?.key ?? ''}`}
              readOnly={!writable} hasMore={!photos && !drive.loading && !!drive.next && !drive.moreError} loadingMore={!photos && drive.loadingMore}
              onLoadMore={() => drive.loadMore()}
              onOpen={openCanvasEntry} openWithOneClick={openWithOneClick ?? false}
              selectionMode={compact && mobileSelecting}
              onSelectionChange={(ids, anchor) => { selected = ids; selectionAnchor = anchor ?? ''; }}
              onContext={(target) => { entryMenu = target; }}
              onCanvasContext={canCreateEntries ? openCanvasMenu : undefined}
              onSelect={selectEntry} onFavorite={(entry) => drive.toggleFavorite(entry)}
              onMoveDrop={dropMove} onUploadDrop={upload} loadThumbnail={thumbnails} loadContent={client.content}
              {gifPlayback} {videoHoverPreview} />
          {/if}
        </div>
        {/snippet}
        {#if photos}{@render photos.gallery(canvas)}{:else}{@render canvas()}{/if}

        <footer class="drive-footer" class:drive-photo-footer={Boolean(photos)}>
          <IndexingStatus {client} {vaultUnlocked} bind:busy={indexingBusy} onSettled={() => photosGallery?.refreshMetadata()} />
          {#if photos}
            {@render photos.footer(selection.length)}
          {:else}
            <span class="drive-footer-details">{drive.total.toLocaleString()} {drive.total === 1n ? 'item' : 'items'}{selected.size ? ` (${selected.size} selected)` : ''}{!drive.totalKnown && drive.next ? ' loaded' : ''}</span>
          {/if}
        </footer>
      </div>
      {#if preview && !photoModal}
        <PaneResize panel="preview" width={previewActualWidth} minimum={minPreviewWidth} maximum={previewMaximum}
          onResize={(width) => { previewWidth = width; }} onCommit={(width) => savePaneWidth(previewPreference, width)} />
        <div class="drive-preview" id="drive-preview" bind:offsetWidth={previewActualWidth}>
          {#if photos}
            {@render photos.preview()}
          {:else}
            <Preview {client} entry={preview} load={client.content} bind:busy={previewBusy} infoOnly modal={compact} path={infoPath} gifPlayback="off"
              onClose={closePreview} onDownload={download} onOpenFolder={openEntry} onOpenFile={openEntry} />
          {/if}
        </div>
      {/if}
      </div>
      {#if photoModal}{@render photos?.preview()}{/if}
      {/snippet}
      {#if section === 'photos'}
        {#key drive.client}
          <PhotosGallery client={drive.client} subjectSection={photoSection?.id} onSubjectChange={() => { closePreview(); clearSelection(); }}
            bind:items={photoEntries} bind:this={photosGallery} bind:busy={photosBusy}
            previewEntry={openedPhoto ?? preview} infoOnly={!openedPhoto} infoModal={compact} bind:visibility={photoVisibility} {vaultUnlocked} {gifPlayback}
            previous={photoNavigation.previous} next={photoNavigation.next} onClose={closePreview} onDownload={download}
            onOpenFolder={openContainingFolder} onOpenFile={openCanvasEntry}>
            {#snippet children(photos)}
              {@render workspaceBody(drive.client!, photos)}
            {/snippet}
          </PhotosGallery>
        {/key}
      {:else}
        {@render workspaceBody(drive.client)}
      {/if}
    </main>
    {#if settingsOpen}
      <Settings client={drive.client} {vaultEnabled} {gifPlayback} onGifPlayback={setGifPlayback}
        {videoHoverPreview} onVideoHoverPreview={setVideoHoverPreview}
        openWithOneClick={openWithOneClick ?? false} onOpenWithOneClick={setOpenWithOneClick}
        onVaultChange={() => publishVaultChange(false)} onClose={() => { settingsOpen = false; }} />
    {/if}
    {#if storageDisk}
      <StorageBreakdown client={drive.client} disk={storageDisk.disk} workspaces={storageDisk.sharing}
        onClose={() => { storageDisk = undefined; }} />
    {/if}
    {#if drive.openedFile}
      <Preview client={drive.client} entry={drive.openedFile} load={drive.client.content} bind:busy={openedFileBusy} photoFullscreen
        {gifPlayback} previous={fileNavigation.previous} next={fileNavigation.next} editOnOpen={isTxtFile(drive.openedFile.name)} onSaveText={saveText} onClose={closeOpenedFile}
        onDownload={download} onOpenFolder={openEntry} />
    {/if}
    {#if entryMenu && (entryMenu.entry || canCreateEntries)}
      {#key entryMenu}
        <EntryMenu target={entryMenu} allowChanges={entryMenu.entry ? !operationBusy : writable}
          favorite={entryMenu.entry && favorites.has(entryMenu.entry.entryId)}
          directoryToHide={canHideCurrentDirectory ? drive.folder ?? undefined : undefined}
          directoryToConfigure={section === 'files' ? drive.folder ?? undefined : undefined}
          allowVisibilityChanges={canSetHidden} selection={contextSelection} onAction={runEntryAction}
          canPaste={Boolean(clipboard)} onPaste={section === 'files' ? paste : undefined}
          onCreate={(kind) => { if (canCreateEntries) pickDialog({ kind }); }}
          onDismiss={() => { entryMenu = undefined; }} />
      {/key}
    {/if}
    {#if searchOpen}
      <SearchDialog client={drive.client} folderId={section === 'files' ? drive.location.folderId : ''} {openWithOneClick}
        bind:semanticEnabled bind:busy={searchBusy} allowChanges={!operationBusy} allowVisibilityChanges={vaultUnlocked} onAction={runEntryAction}
        onClose={() => { searchOpen = false; }} onOpen={openEntry} {initialQuery}
        onTopicsChanged={() => photosGallery?.refresh()} />
    {/if}
    <div class="drive-toasts">
      {#if notice}
        {#key notice}<WorkspaceToast message={notice.message} warning={notice.warning} />{/key}
      {/if}
      {#if drive.changeNotice}
        {#key drive.changeNotice}
          <WorkspaceToast message="Files changed on the server." action={{ label: 'Refresh files', run: refreshView }} />
        {/key}
      {/if}
      {#if drive.error || drive.moreError}
        {#key drive.error || drive.moreError}
          <WorkspaceToast message={drive.error || drive.moreError} warning action={{ label: 'Reload', run: () => drive.refresh() }} />
        {/key}
      {/if}
    </div>
  {/if}

  {#if dialog}
    <dialog class="drive-dialog" bind:this={dialogElement} aria-labelledby="drive-dialog-title"
      oncancel={(event) => { event.preventDefault(); if (!operationBusy) dialog = null; }}>
      <form onsubmit={submitDialog}>
        <h2 id="drive-dialog-title">{dialogTitle}</h2>
        {#if dialog.kind === 'clean-trash'}
          {#if dialog.selection}
            <p>Permanently delete {dialog.selection.length === 1 ? `“${dialog.selection[0].name}”` : `the ${dialog.selection.length} selected items`} from the rubbish bin? This includes any folder contents and cannot be undone.</p>
          {:else if trashTargets}
            <p>Permanently delete {trashTargets.length} {trashTargets.length === 1 ? 'item' : 'items'} from this workspace’s rubbish bin, including folder contents? This cannot be undone.</p>
          {:else if !dialogError}
            <p role="status">Counting items in the rubbish bin…</p>
          {/if}
        {:else if dialog.kind === 'trash'}
          <p>{dialog.entries.length === 1 ? `Move “${dialog.entries[0].name}” to trash?` : `Move ${dialog.entries.length} items to trash?`} Items are permanently deleted after 30 days. You can restore them before then.</p>
        {:else}
          <label for="drive-entry-name">{dialog.kind === 'create-folder' ? 'Folder name' : dialog.kind === 'create-file' ? 'File name' : 'Name'}</label>
          <input id="drive-entry-name" type="text" bind:value={dialogName} maxlength="255" required disabled={operationBusy} />
        {/if}
        {#if dialogError}<p class="drive-gate-error" role="alert">{dialogError}</p>{/if}
        <div class="drive-dialog-actions">
          <button type="button" disabled={operationBusy} onclick={() => { dialog = null; }}>Cancel</button>
          <button type="submit" class:drive-danger={dialog.kind === 'trash' || dialog.kind === 'clean-trash'} class="drive-primary" disabled={operationBusy || (dialog.kind === 'clean-trash' && !trashTargets?.length)}>
            {operationBusy ? 'Working…' : dialog.kind === 'create-folder' ? 'Create folder'
              : dialog.kind === 'create-file' ? 'Create file' : dialog.kind === 'rename' ? 'Save name' : dialog.kind === 'clean-trash' ? 'Delete permanently' : 'Move to trash'}
          </button>
        </div>
      </form>
    </dialog>
  {/if}
</div>
