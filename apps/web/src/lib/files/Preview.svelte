<script lang="ts">
  import { onMount, tick, untrack, type Snippet } from 'svelte';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import { FaceScanStatus, FaceWorkerStatus, type GetPhotoFacesResponse, type PhotoFace, type PhotoFaceGroup } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import { openMediaStream } from './media';
  import { loadPreview, previewMedia, type ContentLoader, type PreviewContent } from './preview';
  import Icon from './Icon.svelte';
  import PdfPreview from './PdfPreview.svelte';
  import PhotoFaces from './PhotoFaces.svelte';
  import { showsFacesTab } from './face-media';
  import { cachedThumbnail, isGif, stillGif, type GifPlayback } from './thumbnail-frame';

  interface Props {
    entry: Entry;
    client?: FileClient;
    load: ContentLoader;
    busy?: boolean;
    modal?: boolean;
    photoFullscreen?: boolean;
    infoOnly?: boolean;
    inlineDetails?: Snippet<[string, number]>;
    path?: string;
    extraDetails?: Snippet;
    imageOverlay?: Snippet;
    onFaceChange?: (face: PhotoFace, renamed: boolean) => void;
    gifPlayback?: GifPlayback;
    previous?: () => void;
    next?: () => void;
    editOnOpen?: boolean;
    onSaveText?: (entry: Entry, text: string, signal: AbortSignal) => Promise<void>;
    onClose: () => void;
    onDownload?: (entry: Entry) => void;
    onOpenFolder?: (entry: Entry) => void;
    onOpenFile?: (entry: Entry) => void;
  }

  type PreviewState =
    | Extract<PreviewContent, { kind: 'text' | 'unavailable' }>
    | { kind: 'image' | 'audio' | 'video'; url: string; thumbnail?: boolean }
    | { kind: 'pdf'; blob: Blob }
    | { kind: 'loading' | 'folder' };

  let { entry, client, load, busy = $bindable(false), modal = false, photoFullscreen = false, infoOnly = false, inlineDetails, path,
    extraDetails, imageOverlay, onFaceChange, gifPlayback = 'hover', previous, next, editOnOpen = false,
    onSaveText, onClose, onDownload, onOpenFolder, onOpenFile }: Props = $props();
  let pageCount = $state(0);
  let panel = $state<HTMLElement>();
  let dialog = $state<HTMLDialogElement>();
  let photoDetailsOpen = $state(false);
  let windowWidth = $state(0);
  let detailsTab = $state<'details' | 'faces'>('details');
  let faces = $state.raw<PhotoFace[]>([]);
  let groups = $state.raw<PhotoFaceGroup[]>([]);
  let activeFaceId = $state('');
  let facesLoading = $state(false);
  let facesScanned = $state(false);
  let faceScan = $state.raw<Pick<GetPhotoFacesResponse, 'scanStatus' | 'workerStatus' | 'maxFileBytes'>>();
  let facesError = $state('');
  let facesRetry = $state(0);
  let navigationVisible = $state(true);
  let navigationTimer: ReturnType<typeof setTimeout>;
  let swipeStart: { id: number; x: number; y: number } | undefined;
  let showDetailsButton = $state<HTMLButtonElement>();
  let hideDetailsButton = $state<HTMLButtonElement>();
  let previousFocus: HTMLElement | undefined;
  let preview: PreviewState = $state({ kind: 'loading' });
  let decodeError = $state(false);
  let stillUrl = $state<string>();
  let gifHover = $state(false);
  let gifOverride = $state<boolean>();
  let editing = $state(false);
  let draft = $state('');
  let initialDraft = $state('');
  let saving = $state(false);
  let saveError = $state('');
  let saveRequest: AbortController | undefined;
  const animateGif = $derived(gifOverride ?? (gifPlayback === 'always' || (gifPlayback === 'hover' && gifHover)));
  const dirty = $derived(editing && draft !== initialDraft);
  let imageWidth = $state(0);
  let imageHeight = $state(0);
  let imageDimensions = $state('');
  let mediaFallback: (() => void) | undefined;
  const titleId = $props.id();
  const detailsId = `${titleId}-details`;
  const entryId = $derived(entry.entryId);
  const entryRevision = $derived(entry.revision);
  const supportsFaces = $derived(!!client && !entry.trashed && entry.kind === EntryKind.FILE
    && showsFacesTab(entry.name));
  const facesVisible = $derived(supportsFaces && detailsTab === 'faces' && (!photoFullscreen || windowWidth > 630 || photoDetailsOpen));
  const faceGroups = $derived(groups.map((group, index) => ({ id: group.groupId, label: group.name || `Unnamed group ${index + 1}` })));
  const faceScanMessage = $derived.by(() => {
    switch (faceScan?.scanStatus) {
      case FaceScanStatus.PAUSED: return 'Face matching is paused. Existing results are kept.';
      case FaceScanStatus.VAULTED: return 'Face recognition skips vaulted files.';
      case FaceScanStatus.OVERSIZED:
        return `Face recognition requires files smaller than ${(Number(faceScan.maxFileBytes) / 1_000_000).toLocaleString()} MB.`;
      case FaceScanStatus.EMPTY: return 'This file is empty.';
      case FaceScanStatus.UNSUPPORTED: return 'Face recognition does not support this file format.';
      case FaceScanStatus.FAILED: return 'Face recognition failed for this file. The scanner will retry.';
      case FaceScanStatus.PROCESSED: return '';
    }
    if (entry.faceMatchingDisabled) return 'Face matching is paused. Existing results are kept.';
    if (faceScan?.scanStatus !== FaceScanStatus.PENDING && facesScanned) return '';
    switch (faceScan?.workerStatus) {
      case FaceWorkerStatus.NOT_CONFIGURED: return 'The face worker is not configured.';
      case FaceWorkerStatus.MODELS_UNAVAILABLE: return 'Face models are unavailable or disabled on the worker.';
      case FaceWorkerStatus.UNAVAILABLE: return 'Waiting for the face worker to reconnect.';
      case FaceWorkerStatus.CHECKING: return 'Connecting to the face worker…';
      default: return facesScanned ? 'Face recognition is updating.' : 'Face recognition is pending.';
    }
  });
  const isModal = $derived(modal || photoFullscreen);
  const typeLabel = $derived(entry.kind === EntryKind.DIRECTORY ? 'Folder'
    : entry.name.includes('.') ? `${entry.name.split('.').at(-1)?.toUpperCase()} file` : 'File');

  $effect(() => { busy = preview.kind === 'loading'; });

  $effect(() => {
    void entryId;
    void entryRevision;
    detailsTab = 'details';
    activeFaceId = '';
  });

  $effect(() => {
    if (!facesVisible || !client) return;
    const source = client;
    const targetId = entryId;
    const expectedRevision = entryRevision;
    void facesRetry;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout>;
    faces = [];
    groups = [];
    activeFaceId = '';
    facesLoading = true;
    facesScanned = false;
    faceScan = undefined;
    facesError = '';
    async function refreshFaces() {
      try {
        const result = await source.search.getPhotoFaces({ entryId: targetId, expectedRevision }, rpcOptions(controller.signal));
        if (controller.signal.aborted) return;
        faces = result.faces;
        groups = result.groups;
        facesScanned = result.scanComplete;
        faceScan = result;
        const { scanStatus, workerStatus } = result;
        const pending = scanStatus === FaceScanStatus.PENDING || scanStatus === FaceScanStatus.FAILED
          || (scanStatus === FaceScanStatus.UNSPECIFIED && !result.scanComplete && !entry.faceMatchingDisabled);
        if (pending && workerStatus !== FaceWorkerStatus.NOT_CONFIGURED) {
          timer = setTimeout(() => { void refreshFaces(); },
            scanStatus === FaceScanStatus.FAILED || workerStatus === FaceWorkerStatus.MODELS_UNAVAILABLE
              || workerStatus === FaceWorkerStatus.UNAVAILABLE ? 10_000 : 3_000);
        }
      } catch (error) {
        if (!controller.signal.aborted) facesError = fileError(error);
      } finally {
        if (!controller.signal.aborted) facesLoading = false;
      }
    }
    void refreshFaces();
    return () => { controller.abort(); clearTimeout(timer); };
  });

  function updateFace(updated: PhotoFace, renamed: boolean) {
    faces = faces.map((face) => face.faceId === updated.faceId ? updated
      : renamed && face.groupId === updated.groupId ? { ...face, groupName: updated.groupName } : face);
    const existing = groups.some((group) => group.groupId === updated.groupId);
    groups = existing ? groups.map((group) => group.groupId === updated.groupId ? { ...group, name: updated.groupName } : group)
      : [...groups, { $typeName: 'arcdos.search.v1.PhotoFaceGroup', groupId: updated.groupId, name: updated.groupName }];
    onFaceChange?.(updated, renamed);
  }

  function tabKeyboard(event: KeyboardEvent) {
    if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(event.key)) return;
    event.preventDefault();
    event.stopPropagation();
    detailsTab = event.key === 'Home' ? 'details' : event.key === 'End' ? 'faces' : detailsTab === 'details' ? 'faces' : 'details';
    const button = (event.currentTarget as HTMLElement).parentElement?.querySelector<HTMLButtonElement>(`[data-tab="${detailsTab}"]`);
    button?.focus();
  }

  $effect(() => {
    const activeDialog = dialog;
    if (!activeDialog) return;
    activeDialog.showModal();
    return () => activeDialog.close();
  });

  $effect(() => {
    if (entry.kind === EntryKind.FILE && entry.entryId) revealNavigation();
    return () => {
      clearTimeout(navigationTimer);
      swipeStart = undefined;
    };
  });

  function revealNavigation() {
    navigationVisible = true;
    clearTimeout(navigationTimer);
    navigationTimer = setTimeout(() => { navigationVisible = false; }, 1_000);
  }

  function startSwipe(event: PointerEvent) {
    if (event.pointerType !== 'touch' || !event.isPrimary || editing || saving) return;
    if (!matchMedia('(max-width: 630px)').matches || !(event.target instanceof Element)) return;
    if (!event.target.closest('.content') || event.target.closest('button, input, textarea, select, a, audio')) return;
    const video = event.target.closest('video');
    // Leave room for native playback controls and the scrubber.
    if (video?.controls && event.clientY >= video.getBoundingClientRect().bottom - 56) return;
    swipeStart = { id: event.pointerId, x: event.clientX, y: event.clientY };
  }

  function finishSwipe(event: PointerEvent) {
    const start = swipeStart;
    if (start?.id !== event.pointerId) return;
    swipeStart = undefined;
    const dx = event.clientX - start.x;
    const dy = event.clientY - start.y;
    if (Math.abs(dx) >= 48 && Math.abs(dx) > Math.abs(dy) * 1.5) navigate(dx < 0 ? next : previous);
  }

  function sizeLabel() {
    if (entry.kind === EntryKind.DIRECTORY) return 'Not calculated';
    const bytes = Number(entry.sizeBytes);
    const units = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB', 'EiB'];
    const unit = bytes ? Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), units.length - 1) : 0;
    return `${(bytes / 1024 ** unit).toLocaleString(undefined, { maximumFractionDigits: unit ? 1 : 0 })} ${units[unit]}`;
  }

  function modifiedLabel() {
    if (!entry.modifiedAt) return 'Unknown';
    const date = new Date(Number(entry.modifiedAt.seconds) * 1000);
    return Number.isNaN(date.valueOf()) ? 'Unknown'
      : new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' }).format(date);
  }

  function canLeave() {
    return !saving && (!dirty || window.confirm('Discard unsaved changes?'));
  }

  function close() {
    if (!canLeave()) return;
    onClose();
    if (previousFocus?.isConnected) previousFocus.focus();
  }

  function navigate(action?: () => void) {
    if (action && canLeave()) action();
  }

  function keyboard(event: KeyboardEvent) {
    if (event.defaultPrevented || event.altKey || event.metaKey || event.ctrlKey) return;
    if (event.target instanceof HTMLElement && (event.target.isContentEditable
      || event.target.closest('input, textarea, select, video, audio'))) return;
    const action = event.key === 'ArrowLeft' ? previous : event.key === 'ArrowRight' ? next : undefined;
    if (!action) return;
    event.preventDefault();
    event.stopPropagation();
    navigate(action);
  }

  function beginEdit() {
    if (preview.kind !== 'text' || preview.truncated) return;
    initialDraft = draft = preview.text.replaceAll(/\r\n?/g, '\n');
    saveError = '';
    editing = true;
  }

  async function saveText(event: SubmitEvent) {
    event.preventDefault();
    if (preview.kind !== 'text' || !onSaveText || !dirty || saving) return;
    let text = draft;
    if (preview.text.includes('\r\n') && !preview.text.replaceAll('\r\n', '').includes('\n')) {
      text = text.replaceAll('\n', '\r\n');
    } else if (preview.text.includes('\r') && !preview.text.includes('\n')) {
      text = text.replaceAll('\n', '\r');
    }
    if (new TextEncoder().encode(text).length > 128 * 1024) {
      saveError = 'Keep the file at or below 128 KiB to save changes.';
      return;
    }
    const request = new AbortController();
    saveRequest = request;
    saving = true;
    saveError = '';
    try {
      await onSaveText(entry, text, request.signal);
      if (!request.signal.aborted) {
        preview = { kind: 'text', text, truncated: false };
        initialDraft = draft;
        editing = editOnOpen;
      }
    } catch (error) {
      if (!request.signal.aborted) saveError = error instanceof Error ? error.message : 'Could not save this file.';
    } finally {
      if (saveRequest === request) {
        saving = false;
        saveRequest = undefined;
      }
    }
  }

  async function showPhotoDetails(show: boolean) {
    photoDetailsOpen = show;
    if (!show) { detailsTab = 'details'; activeFaceId = ''; }
    await tick();
    (show ? hideDetailsButton : showDetailsButton)?.focus();
  }

  onMount(() => {
    if (inlineDetails) return;
    function escape(event: KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog[open], :popover-open')) return;
      event.preventDefault();
      event.stopPropagation();
      close();
    }
    window.addEventListener('keydown', escape, true);
    return () => {
      window.removeEventListener('keydown', escape, true);
    };
  });

  $effect(() => {
    const selected = entry;
    pageCount = 0;
    const metadataOnly = infoOnly;
    const activeClient = client;
    const startEditing = editOnOpen && !!onSaveText;
    untrack(() => {
      if (!isModal && document.activeElement instanceof HTMLElement && !panel?.contains(document.activeElement)) {
        previousFocus = document.activeElement;
      }
    });
    const getContent = load;
    const controller = new AbortController();
    const stream = new AbortController();
    let objectUrl: string | undefined;
    let posterUrl: string | undefined;
    stillUrl = undefined;
    gifOverride = undefined;
    gifHover = false;
    editing = false;
    preview = { kind: 'loading' };
    decodeError = false;
    imageDimensions = '';

    async function boundedPreview() {
      try {
        const result = await loadPreview(selected, getContent, controller.signal);
        if (controller.signal.aborted) return;
        if (result.kind === 'pdf') {
          preview = { kind: 'pdf', blob: result.blob };
        } else if ('blob' in result) {
          objectUrl = URL.createObjectURL(result.blob);
          if (result.kind === 'image' && isGif(selected.name)) {
            const poster = await stillGif(result.blob).catch(() => null);
            if (controller.signal.aborted) return;
            if (poster) stillUrl = posterUrl = URL.createObjectURL(poster);
          }
          preview = { kind: result.kind, url: objectUrl };
        } else {
          preview = result;
          if (startEditing) beginEdit();
        }
      } catch (error) {
        if (controller.signal.aborted) return;
        preview = {
          kind: 'unavailable',
          message: error instanceof Error ? error.message : 'Could not load this preview.'
        };
      }
    }

    async function startPreview() {
      if (selected.kind === EntryKind.DIRECTORY) {
        preview = { kind: 'folder' };
        return;
      }
      if (selected.trashed) {
        preview = { kind: 'unavailable', message: 'Restore this item to preview its contents.' };
        return;
      }
      const media = previewMedia(selected.name);
      if (metadataOnly || (inlineDetails && media?.kind === 'image' && selected.sizeBytes > BigInt(media.limit))) {
        if (media?.kind !== 'image') {
          preview = { kind: 'unavailable', message: '' };
          return;
        }
        if (activeClient && selected.sizeBytes > BigInt(media.limit)) {
          const thumbnail = await cachedThumbnail(selected, activeClient, controller.signal).catch(() => null);
          if (controller.signal.aborted) return;
          if (thumbnail) {
            objectUrl = URL.createObjectURL(thumbnail.blob);
            preview = { kind: 'image', url: objectUrl, thumbnail: true };
          } else {
            preview = { kind: 'unavailable', message: '' };
          }
          return;
        }
      }
      if (selected.kind === EntryKind.FILE && !selected.trashed && (media?.kind === 'audio' || media?.kind === 'video')) {
        const url = await openMediaStream(selected.entryId, media.type, getContent, stream.signal)
          .catch(() => null);
        if (controller.signal.aborted) return;
        if (url) {
          mediaFallback = () => {
            mediaFallback = undefined;
            stream.abort();
            preview = { kind: 'loading' };
            void boundedPreview();
          };
          preview = { kind: media.kind, url };
          return;
        }
      }
      await boundedPreview();
    }

    void startPreview();

    return () => {
      mediaFallback = undefined;
      controller.abort();
      stream.abort();
      saveRequest?.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
      if (posterUrl) URL.revokeObjectURL(posterUrl);
    };
  });

  function playbackError() {
    if (mediaFallback) mediaFallback();
    else decodeError = true;
  }

  function recordImageDimensions(event: Event) {
    const image = event.currentTarget;
    if (image instanceof HTMLImageElement) imageDimensions = `${image.naturalWidth} × ${image.naturalHeight}`;
  }
</script>

<svelte:window bind:innerWidth={windowWidth} />

{#snippet closeButton()}
  <button type="button" class="close" aria-label={infoOnly ? 'Close info' : 'Close preview'} onclick={close}><Icon name="close" size={20} /></button>
{/snippet}

{#snippet header()}
  <header>
    <div class="preview-title">
      <p>{infoOnly ? 'Info' : 'Details'}</p>
      <h2 id={titleId}>{entry.name}</h2>
    </div>
    <div class="header-actions">
      {#if photoFullscreen}
        <button type="button" class="hide-details" bind:this={hideDetailsButton} aria-label="Hide details"
          aria-controls={detailsId} onclick={() => showPhotoDetails(false)}><Icon name="chevron-right" size={20} /></button>
      {/if}
      {@render closeButton()}
    </div>
  </header>
{/snippet}

{#snippet fileDetails()}
  <dl class="details">
    <div><dt>Type</dt><dd>{typeLabel}</dd></div>
    <div><dt>Size</dt><dd title={entry.kind === EntryKind.FILE ? `${entry.sizeBytes.toLocaleString()} bytes` : undefined}>{sizeLabel()}</dd></div>
    <div><dt>Modified</dt><dd>{modifiedLabel()}</dd></div>
    {#if infoOnly}
      {#if path}<div><dt>Location</dt><dd>{path}</dd></div>{/if}
      {#if imageDimensions}<div><dt>Dimensions</dt><dd>{imageDimensions}</dd></div>{/if}
      <div><dt>Visibility</dt><dd>{entry.trashed ? 'In rubbish bin' : entry.hidden ? 'Vaulted' : 'Open'}</dd></div>
      <div><dt>Indexing</dt><dd>{entry.indexingDisabledByParent ? 'Paused by parent folder' : entry.indexingDisabled ? 'Paused' : 'Enabled'}</dd></div>
      {#if entry.kind === EntryKind.DIRECTORY || supportsFaces}
        <div><dt>Face matching</dt><dd>{entry.faceMatchingDisabledByParent ? 'Paused by parent folder' : entry.faceMatchingDisabled ? 'Paused' : 'Enabled'}</dd></div>
      {/if}
    {/if}
  </dl>
{/snippet}

{#snippet detailTabs()}
  {#if supportsFaces}
    <div class="detail-tabs" role="tablist" aria-label="File details">
      {#each ['details', 'faces'] as tab (tab)}
        <button type="button" role="tab" data-tab={tab} id={`${detailsId}-${tab}-tab`}
          aria-selected={detailsTab === tab} aria-controls={`${detailsId}-${tab}-panel`}
          tabindex={detailsTab === tab ? 0 : -1} onkeydown={tabKeyboard}
          onclick={() => { detailsTab = tab as 'details' | 'faces'; }}>{tab === 'details' ? 'Details' : 'Faces'}</button>
      {/each}
    </div>
  {/if}
{/snippet}

{#snippet facesDetails()}
  <div class="faces-details" id={`${detailsId}-faces-panel`} role="tabpanel" aria-labelledby={`${detailsId}-faces-tab`} tabindex="0">
    {#if facesLoading}<p role="status">Loading faces…</p>
    {:else if facesError}<p role="alert">{facesError}</p><button type="button" onclick={() => { facesRetry += 1; }}>Retry</button>
    {:else}
      {#if faces.length && client}
        <PhotoFaces {client} {entry} {faces} groups={faceGroups} bind:activeId={activeFaceId} onChange={updateFace}
          imageUrl={preview.kind === 'image' && !decodeError ? (isGif(entry.name) && !preview.thumbnail ? stillUrl : preview.url) : undefined}
          {imageWidth} {imageHeight} />
      {:else if faceScan?.scanStatus === FaceScanStatus.PROCESSED
          || (facesScanned && (!faceScan || faceScan.scanStatus === FaceScanStatus.UNSPECIFIED))}<p>No faces detected.</p>
      {/if}
      {#if faceScanMessage}<p role="status">{faceScanMessage}</p>{/if}
    {/if}
  </div>
{/snippet}

{#snippet mediaContent()}
  <div class="content" class:reading-text={preview.kind === 'text'} aria-busy={preview.kind === 'loading'}>
    {#if preview.kind === 'loading'}
      <p class="message" role="status">Loading preview…</p>
    {:else if preview.kind === 'folder'}
      <p class="message">{entry.trashed ? 'Restore this folder to open it.' : 'Open this folder to view its contents.'}</p>
    {:else if preview.kind === 'unavailable'}
      <p class="message" role="status">{preview.message}</p>
    {:else if decodeError}
      <p class="message" role="status">This browser could not render the file.</p>
    {:else if preview.kind === 'text'}
      {#if editing}
        <form class="text-editor" onsubmit={saveText}>
          <label for={`${titleId}-text`}>Edit file contents</label>
          <textarea id={`${titleId}-text`} bind:value={draft} spellcheck="false" disabled={saving}></textarea>
          {#if saveError}<p class="notice" role="alert">{saveError}</p>{/if}
          <div class="text-actions">
            <button type="button" disabled={saving} onclick={() => { if (canLeave()) editing = false; }}>Cancel</button>
            <button type="submit" class="download" disabled={!dirty || saving}>{saving ? 'Saving…' : 'Save changes'}</button>
          </div>
        </form>
      {:else}
        {#if preview.truncated}
          <p class="notice">Showing the first 128 KiB. Download to read the full file.</p>
        {:else if onSaveText}
          <div class="text-actions"><button type="button" onclick={beginEdit}>Edit text</button></div>
        {/if}
        <pre aria-label="File contents"><code>{preview.text || 'Empty file'}</code></pre>
      {/if}
    {:else if preview.kind === 'image'}
      {@const gif = isGif(entry.name) && !preview.thumbnail}
      {@const imageUrl = gif && !animateGif ? stillUrl : preview.url}
      {#if imageUrl}
        {#if imageOverlay || supportsFaces}
          <div class="annotated-photo">
            <img src={imageUrl} alt={entry.name} bind:clientWidth={imageWidth} bind:clientHeight={imageHeight}
              onload={infoOnly && !preview.thumbnail ? recordImageDimensions : undefined}
              onpointerenter={(event) => { if (event.pointerType !== 'touch') gifHover = true; }}
              onpointerleave={() => { gifHover = false; }}
              onerror={() => { decodeError = true; }} />
            {#if imageWidth && imageHeight}
              <div class="image-overlay" style:width={`${imageWidth}px`} style:height={`${imageHeight}px`}>
                {@render imageOverlay?.()}
                {#if facesVisible}
                  {#each faces as face, index (face.faceId)}
                    {#if !face.hidden}
                      <button type="button" class="face-box" class:current={activeFaceId === face.faceId}
                        style:left={`${face.left * 100}%`} style:top={`${face.top * 100}%`}
                        style:width={`${(face.right - face.left) * 100}%`} style:height={`${(face.bottom - face.top) * 100}%`}
                        aria-label={`Select face ${index + 1}`} onclick={() => { activeFaceId = face.faceId; }}><span>{index + 1}</span></button>
                    {/if}
                  {/each}
                {/if}
              </div>
            {/if}
          </div>
        {:else}
          <img src={imageUrl} alt={entry.name}
            onload={infoOnly && !preview.thumbnail ? recordImageDimensions : undefined}
            onpointerenter={(event) => { if (event.pointerType !== 'touch') gifHover = true; }}
            onpointerleave={() => { gifHover = false; }}
            onerror={() => { decodeError = true; }} />
        {/if}
      {/if}
      {#if gif}
        <button type="button" class="gif-control" onclick={() => { gifOverride = !animateGif; }}>
          {animateGif ? 'Pause GIF' : 'Play GIF'}
        </button>
      {/if}
    {:else if preview.kind === 'pdf'}
      <PdfPreview fit={!!inlineDetails} bind:pageCount blob={preview.blob} name={entry.name} />
    {:else if preview.kind === 'audio'}
      <audio src={preview.url} aria-label={entry.name} controls preload="metadata" onerror={playbackError}></audio>
    {:else if preview.kind === 'video'}
      <!-- svelte-ignore a11y_media_has_caption (Uploaded videos may provide their own embedded caption tracks.) -->
      <video src={preview.url} aria-label={entry.name} controls playsinline preload="metadata" onerror={playbackError}></video>
    {/if}
  </div>
{/snippet}

{#snippet footer()}
  <footer>
    {#if entry.kind === EntryKind.DIRECTORY}
      <button type="button" class="download" disabled={entry.trashed} onclick={() => onOpenFolder?.(entry)}>Open folder</button>
    {:else}
      {#if infoOnly && onOpenFile}
        <button type="button" class="open-file" disabled={entry.trashed} onclick={() => onOpenFile?.(entry)}>Open file</button>
      {/if}
      <button type="button" class="download" disabled={entry.trashed} onclick={() => onDownload?.(entry)}>Download</button>
    {/if}
  </footer>
{/snippet}

{#snippet navigationButtons()}
  {#if entry.kind === EntryKind.FILE}
    <nav class="preview-navigation" class:navigation-hidden={!navigationVisible} aria-label="Preview navigation">
      <button type="button" aria-label="Previous file" title="Previous file" disabled={!previous || saving}
        onclick={() => navigate(previous)}><Icon name="chevron-left" size={22} /></button>
      <button type="button" aria-label="Next file" title="Next file" disabled={!next || saving}
        onclick={() => navigate(next)}><Icon name="chevron-right" size={22} /></button>
    </nav>
  {/if}
{/snippet}

{#snippet contents()}
  {@render header()}
  {@render detailTabs()}
  {#if infoOnly}
    <div class="info-content">
      {#if preview.kind === 'image' && !decodeError}<div class="info-image">{@render mediaContent()}</div>{/if}
      {#if detailsTab === 'details'}
        <div id={`${detailsId}-details-panel`} role={supportsFaces ? 'tabpanel' : undefined}
          aria-labelledby={supportsFaces ? `${detailsId}-details-tab` : undefined}>
          {@render fileDetails()}
          {@render extraDetails?.()}
        </div>
      {:else if facesVisible}
        {@render facesDetails()}
      {/if}
    </div>
  {:else}
  {#if detailsTab === 'details'}
    <div id={`${detailsId}-details-panel`} role={supportsFaces ? 'tabpanel' : undefined}
      aria-labelledby={supportsFaces ? `${detailsId}-details-tab` : undefined}>
      {@render fileDetails()}
      {@render extraDetails?.()}
    </div>
  {/if}
  {@render navigationButtons()}
  {@render mediaContent()}
  {#if facesVisible}{@render facesDetails()}{/if}
  {/if}
  {@render footer()}
{/snippet}

{#if inlineDetails}
  <div class="inline-media">{@render mediaContent()}</div>
  {@render inlineDetails(sizeLabel(), pageCount)}
{:else if isModal}
  <dialog class="preview preview-modal" class:photo-fullscreen={photoFullscreen} class:info-panel={infoOnly}
    class:photo-details-open={photoDetailsOpen} bind:this={dialog} aria-labelledby={titleId}
    onkeydown={keyboard}
    onclick={revealNavigation} onpointerdown={startSwipe} onpointerup={finishSwipe}
    onpointercancel={() => { swipeStart = undefined; }}
    oncancel={(event) => { event.preventDefault(); close(); }}>
    {#if photoFullscreen}
      <aside class="photo-details-pane" id={detailsId} aria-label="Details">
        {@render header()}
        {@render detailTabs()}
        {#if detailsTab === 'details'}
          <div id={`${detailsId}-details-panel`} role={supportsFaces ? 'tabpanel' : undefined}
            aria-labelledby={supportsFaces ? `${detailsId}-details-tab` : undefined}>
            {@render fileDetails()}
            {@render extraDetails?.()}
          </div>
        {:else if facesVisible}
          {@render facesDetails()}
        {/if}
        {@render footer()}
      </aside>
      <div class="viewer-actions">
        <button type="button" bind:this={showDetailsButton} aria-label="Show details" title="Show details"
          aria-controls={detailsId} aria-expanded={photoDetailsOpen} onclick={() => showPhotoDetails(true)}><Icon name="info" size={20} /></button>
        {@render closeButton()}
      </div>
      {@render mediaContent()}
      {@render navigationButtons()}
    {:else}
      {@render contents()}
    {/if}
  </dialog>
{:else}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions (Arrow keys navigate between files in this preview.) -->
  <aside class="preview preview-drawer" class:info-panel={infoOnly} bind:this={panel} aria-labelledby={titleId} onkeydown={keyboard}>
    {@render contents()}
  </aside>
{/if}

<style>
  .info-content { flex: 1; min-height: 0; overflow: auto; }
  .info-image { padding: .8rem 1rem 0; }
  .info-image .content { justify-items: center; border-radius: .45rem; }
  .info-image .content img { display: block; max-height: 10rem; object-fit: contain; }
  .info-image .annotated-photo { min-height: 0; }
  .info-panel .faces-details { max-height: none; }
  .preview-modal.info-panel { max-width: 27rem; height: auto; max-height: calc(100dvh - 2rem); }
  .open-file { padding-inline: .7rem; border-color: var(--drive-border); }
  .detail-tabs { display: flex; flex: none; gap: .5rem; padding: .35rem 1rem 0; border-bottom: 1px solid var(--drive-border); }
  .detail-tabs button { flex: 1; border-radius: 0; border-bottom: 2px solid transparent; }
  .detail-tabs button[aria-selected="true"] { color: var(--drive-accent); border-bottom-color: var(--drive-accent); font-weight: 650; }
  .faces-details { padding: 1rem; overflow: auto; flex: none; max-height: 45dvh; }
  .photo-details-pane .faces-details { max-height: none; }
  .faces-details p { margin: 0 0 .75rem; color: var(--drive-muted); font-size: .85rem; }
  .face-box { position: absolute; min-height: 0; padding: 0; border: 2px solid #fff; outline: 1px solid #16262e;
    border-radius: 0; background: transparent; color: #fff; pointer-events: auto; cursor: pointer; }
  .face-box.current, .face-box:focus-visible { border-color: #f5cd69; }
  .face-box span { position: absolute; top: 0; left: 0; background: #16262e; padding: .08rem .3rem; font-size: .75rem; }
  .preview {
    box-sizing: border-box;
    flex: none;
    flex-direction: column;
    min-height: 0;
    padding: 0;
    border: 0;
    color: var(--drive-text, #24342b);
    background: var(--drive-surface, #fff);
  }

  .preview-drawer {
    display: flex;
    flex: 1;
    width: 100%;
    max-height: 100%;
    border-left: 1px solid var(--drive-border, #dce2db);
    box-shadow: -8px 0 24px var(--drive-shadow, #182a200a);
  }

  .preview-modal {
    width: min(60rem, calc(100vw - 1.5rem));
    height: min(46rem, calc(100dvh - 1.5rem));
    border: 1px solid var(--drive-border);
    border-radius: 0.95rem;
    box-shadow: 0 1.5rem 5rem var(--drive-shadow);
  }

  .preview-modal[open] { display: flex; }
  .preview-modal::backdrop { background: var(--drive-scrim); }

  .photo-fullscreen[open] {
    position: fixed;
    inset: 0;
    display: grid;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr) clamp(17rem, 27vw, 23rem);
    width: 100%;
    height: 100dvh;
    max-width: none;
    max-height: none;
    margin: 0;
    overflow: hidden;
    border: 0;
    border-radius: 0;
  }

  .photo-details-pane {
    display: flex;
    grid-area: 1 / 2;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    overflow: auto;
    overscroll-behavior: contain;
    background: var(--drive-surface, #fff);
  }

  .photo-details-pane header {
    position: sticky;
    z-index: 1;
    top: 0;
    background: inherit;
  }

  .photo-details-pane footer { margin-top: auto; }

  .photo-fullscreen .content {
    grid-area: 1 / 1;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    justify-items: center;
    overflow: hidden;
    container-type: size;
    background: #141719;
  }

  .content { position: relative; }
  .inline-media { display: flex; flex: 1; min-height: 0; container-type: size; }
  .inline-media .content { grid-template: minmax(0, 1fr) / minmax(0, 1fr); min-width: 0; }
  .inline-media :is(img, video) { max-height: 100cqh; }
  .photo-fullscreen .reading-text {
    justify-items: stretch;
    grid-template: auto minmax(0, 1fr) / minmax(0, 1fr);
    overflow: auto;
    background: var(--drive-panel);
  }
  .photo-fullscreen .reading-text:has(.text-editor) { grid-template-rows: minmax(0, 1fr); }
  .text-editor { display: flex; flex-direction: column; min-height: 12rem; gap: .55rem; padding: 1rem; }
  .text-editor textarea {
    flex: 1;
    color: var(--drive-text);
    background: var(--drive-surface);
    border: 1px solid var(--drive-border);
    border-radius: .4rem;
    padding: .65rem;
    font: .9rem/1.5 ui-monospace, monospace;
  }
  .text-actions { display: flex; justify-content: flex-end; gap: .5rem; padding: .5rem 1rem; }
  .text-editor .text-actions { padding: 0; }
  .preview-navigation { display: flex; justify-content: space-between; padding: .4rem 1rem; }
  .preview-navigation button { display: grid; place-items: center; min-width: 2.75rem; min-height: 2.75rem; }
  .photo-fullscreen .preview-navigation {
    grid-area: 1 / 1;
    align-self: center;
    z-index: 1;
    pointer-events: none;
  }
  .photo-fullscreen .preview-navigation button, .gif-control {
    border-color: #ffffff59;
    background: #141719db;
    color: #fff;
    pointer-events: auto;
  }
  .photo-fullscreen .preview-navigation button:hover, .gif-control:hover { background: #333638; }
  .photo-fullscreen .reading-text { padding-inline: 3.2rem; }
  .gif-control { position: absolute; inset: auto auto max(1rem, env(safe-area-inset-bottom)) 1rem; }
  .photo-fullscreen :is(img, video) { max-height: 100dvh; max-height: 100cqh; }
  .photo-fullscreen .annotated-photo { width: 100%; }
  .photo-fullscreen .message { color: #e8ebea; }
  .viewer-actions, .hide-details { display: none; }
  .header-actions { display: flex; align-items: center; flex: none; }

  header, footer {
    display: flex;
    flex: none;
    justify-content: space-between;
    align-items: center;
    gap: 0.75rem;
    padding: 1rem;
  }

  header {
    border-bottom: 1px solid var(--drive-border, #dce2db);
  }

  footer {
    justify-content: flex-end;
    border-top: 1px solid var(--drive-border, #dce2db);
  }

  .preview-title {
    min-width: 0;
  }

  .preview-title p {
    margin: 0 0 0.125rem;
    font-size: 0.75rem;
    font-weight: 700;
    color: var(--drive-muted, #55665d);
  }

  h2 {
    margin: 0;
    font-size: 1.125rem;
    overflow-wrap: anywhere;
  }

  button {
    flex: none;
    min-height: 2.75rem;
    border: 1px solid transparent;
    border-radius: 0.5rem;
    color: inherit;
    background: transparent;
    font: inherit;
    cursor: pointer;
  }

  button:focus-visible {
    outline: 2px solid var(--drive-accent, #206744);
    outline-offset: 2px;
  }

  .close {
    display: grid;
    width: 2.75rem;
    place-items: center;
  }

  .close:hover {
    background: var(--drive-hover, #f3f6f2);
  }

  .download {
    padding-inline: 1rem;
    color: var(--drive-on-accent, #fff);
    background: var(--drive-accent, #206744);
    font-weight: 650;
  }

  .content {
    display: grid;
    flex: 1;
    min-height: 0;
    align-items: center;
    overflow: auto;
    background: var(--drive-bg, #f3f6f2);
  }

  .message, .notice {
    margin: 0;
    padding: 1rem;
    color: var(--drive-muted, #55665d);
  }

  .message {
    text-align: center;
  }

  .notice {
    padding-bottom: 0;
    font-size: 0.875rem;
  }

  pre {
    box-sizing: border-box;
    margin: 0;
    padding: 1rem;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    align-self: start;
  }

  img, video {
    display: block;
    max-width: 100%;
    max-height: 67dvh;
    margin: 0 auto;
    object-fit: contain;
  }

  .annotated-photo { position: relative; min-width: 0; }
  .image-overlay { position: absolute; top: 0; left: 50%; transform: translateX(-50%); pointer-events: none; }

  audio {
    width: min(28rem, calc(100% - 2rem));
    margin: 1rem auto;
  }

  .details { display: grid; flex: none; gap: 0.55rem; margin: 0; padding: 1rem; border-bottom: 1px solid var(--drive-border, #dce2db); }
  .details div { display: grid; grid-template-columns: 4.5rem minmax(0, 1fr); gap: 0.5rem; }
  dt { color: var(--drive-muted, #55665d); }
  dd { margin: 0; overflow-wrap: anywhere; }
  button:disabled { opacity: 0.5; cursor: default; }

  @media (max-width: 630px) {
    .preview-drawer { position: fixed; inset: 3rem 0 0 auto; z-index: 25; width: min(25rem, calc(100vw - 1rem)); min-width: 0; max-height: none; box-shadow: -12px 0 36px var(--drive-shadow, #182a2029); }
    .photo-fullscreen[open] { grid-template-columns: minmax(0, 1fr); }
    .photo-fullscreen .content { touch-action: pan-y pinch-zoom; }
    .preview-navigation.navigation-hidden { visibility: hidden; }
    .photo-fullscreen .reading-text { padding-inline: 0; }
    .photo-details-pane {
      display: none;
      position: absolute;
      inset: 0 0 0 auto;
      z-index: 2;
      width: min(23rem, 90vw);
      padding-bottom: env(safe-area-inset-bottom);
      box-shadow: -12px 0 36px #0006;
    }
    .photo-details-pane header { padding-top: max(1rem, env(safe-area-inset-top)); }
    .viewer-actions {
      position: absolute;
      inset: max(.75rem, env(safe-area-inset-top)) max(.75rem, env(safe-area-inset-right)) auto auto;
      z-index: 1;
      display: flex;
      gap: .4rem;
    }
    .viewer-actions button, .hide-details { display: grid; width: 2.75rem; place-items: center; }
    .viewer-actions button { background: #141719db; color: #fff; border-color: #ffffff59; }
    .viewer-actions button:hover { background: #333638; }
    .hide-details:hover { background: var(--drive-hover, #f3f6f2); }
    .photo-details-open .photo-details-pane { display: flex; }
    .photo-details-open .viewer-actions { display: none; }
  }
</style>
