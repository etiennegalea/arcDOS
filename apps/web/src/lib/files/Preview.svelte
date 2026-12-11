<script lang="ts">
  import { onMount, tick, untrack, type Snippet } from 'svelte';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import { openMediaStream } from './media';
  import { loadPreview, previewMedia, type ContentLoader, type PreviewContent } from './preview';
  import Icon from './Icon.svelte';

  interface Props {
    entry: Entry;
    load: ContentLoader;
    busy?: boolean;
    modal?: boolean;
    photoFullscreen?: boolean;
    extraDetails?: Snippet;
    imageOverlay?: Snippet;
    onClose: () => void;
    onDownload: (entry: Entry) => void;
    onOpenFolder: (entry: Entry) => void;
  }

  type PreviewState =
    | Extract<PreviewContent, { kind: 'text' | 'unavailable' }>
    | { kind: 'image' | 'pdf' | 'audio' | 'video'; url: string }
    | { kind: 'loading' | 'folder' };

  let { entry, load, busy = $bindable(false), modal = false, photoFullscreen = false, extraDetails, imageOverlay, onClose, onDownload, onOpenFolder }: Props = $props();
  let panel = $state<HTMLElement>();
  let dialog = $state<HTMLDialogElement>();
  let photoDetailsOpen = $state(false);
  let showDetailsButton = $state<HTMLButtonElement>();
  let hideDetailsButton = $state<HTMLButtonElement>();
  let previousFocus: HTMLElement | undefined;
  let preview: PreviewState = $state({ kind: 'loading' });
  let decodeError = $state(false);
  let imageWidth = $state(0);
  let imageHeight = $state(0);
  let mediaFallback: (() => void) | undefined;
  const titleId = $props.id();
  const detailsId = `${titleId}-details`;
  const isModal = $derived(modal || photoFullscreen);
  const typeLabel = $derived(entry.kind === EntryKind.DIRECTORY ? 'Folder'
    : entry.name.includes('.') ? `${entry.name.split('.').at(-1)?.toUpperCase()} file` : 'File');

  $effect(() => { busy = preview.kind === 'loading'; });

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

  function close() {
    onClose();
    if (previousFocus?.isConnected) previousFocus.focus();
  }

  async function showPhotoDetails(show: boolean) {
    photoDetailsOpen = show;
    await tick();
    (show ? hideDetailsButton : showDetailsButton)?.focus();
  }

  onMount(() => {
    const activeDialog = dialog;
    if (activeDialog) {
      activeDialog.showModal();
      return () => activeDialog.close();
    }
    function escape(event: KeyboardEvent) {
      if (event.key !== 'Escape' || event.defaultPrevented || document.querySelector('dialog[open]')) return;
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
    untrack(() => {
      if (!isModal && document.activeElement instanceof HTMLElement && !panel?.contains(document.activeElement)) {
        previousFocus = document.activeElement;
      }
    });
    const getContent = load;
    const controller = new AbortController();
    const stream = new AbortController();
    let objectUrl: string | undefined;
    preview = { kind: 'loading' };
    decodeError = false;

    async function boundedPreview() {
      try {
        const result = await loadPreview(selected, getContent, controller.signal);
        if (controller.signal.aborted) return;
        if (result.kind === 'pdf' && navigator.pdfViewerEnabled === false) {
          preview = { kind: 'unavailable', message: 'This browser has no built-in PDF viewer.' };
        } else if ('blob' in result) {
          objectUrl = URL.createObjectURL(result.blob);
          preview = { kind: result.kind, url: objectUrl };
        } else {
          preview = result;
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
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  });

  function playbackError() {
    if (mediaFallback) mediaFallback();
    else decodeError = true;
  }

</script>

{#snippet closeButton()}
  <button type="button" class="close" aria-label="Close preview" onclick={close}><Icon name="close" size={20} /></button>
{/snippet}

{#snippet header()}
  <header>
    <div class="preview-title">
      <p>Details</p>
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
  </dl>
{/snippet}

{#snippet mediaContent()}
  <div class="content" aria-busy={preview.kind === 'loading'}>
    {#if preview.kind === 'loading'}
      <p class="message" role="status">Loading preview…</p>
    {:else if preview.kind === 'folder'}
      <p class="message">{entry.trashed ? 'Restore this folder to open it.' : 'Open this folder to view its contents.'}</p>
    {:else if preview.kind === 'unavailable'}
      <p class="message" role="status">{preview.message}</p>
    {:else if decodeError}
      <p class="message" role="status">This browser could not render the file.</p>
    {:else if preview.kind === 'text'}
      {#if preview.truncated}
        <p class="notice">Showing the first 128 KiB. Download to read the full file.</p>
      {/if}
      <pre aria-label="File contents"><code>{preview.text || 'Empty file'}</code></pre>
    {:else if preview.kind === 'image'}
      {#if imageOverlay}
        <div class="annotated-photo">
          <img src={preview.url} alt={entry.name} bind:clientWidth={imageWidth} bind:clientHeight={imageHeight}
            onerror={() => { decodeError = true; }} />
          {#if imageWidth && imageHeight}
            <div class="image-overlay" style:width={`${imageWidth}px`} style:height={`${imageHeight}px`}>
              {@render imageOverlay()}
            </div>
          {/if}
        </div>
      {:else}
        <img src={preview.url} alt={entry.name} onerror={() => { decodeError = true; }} />
      {/if}
    {:else if preview.kind === 'pdf'}
      <!-- The native viewer isolates PDF content. The URL is a validated, typed PDF Blob. -->
      <iframe src={preview.url} title={`PDF preview of ${entry.name}`} referrerpolicy="no-referrer"></iframe>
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
      <button type="button" class="download" disabled={entry.trashed} onclick={() => onOpenFolder(entry)}>Open folder</button>
    {:else}
      <button type="button" class="download" disabled={entry.trashed} onclick={() => onDownload(entry)}>Download</button>
    {/if}
  </footer>
{/snippet}

{#snippet contents()}
  {@render header()}
  {@render fileDetails()}
  {@render mediaContent()}
  {@render extraDetails?.()}
  {@render footer()}
{/snippet}

{#if isModal}
  <dialog class="preview preview-modal" class:photo-fullscreen={photoFullscreen}
    class:photo-details-open={photoDetailsOpen} bind:this={dialog} aria-labelledby={titleId}
    oncancel={(event) => { event.preventDefault(); close(); }}>
    {#if photoFullscreen}
      <aside class="photo-details-pane" id={detailsId} aria-label="Details">
        {@render header()}
        {@render fileDetails()}
        {@render extraDetails?.()}
        {@render footer()}
      </aside>
      <div class="viewer-actions">
        <button type="button" bind:this={showDetailsButton} aria-label="Show details" title="Show details"
          aria-controls={detailsId} aria-expanded={photoDetailsOpen} onclick={() => showPhotoDetails(true)}><Icon name="info" size={20} /></button>
        {@render closeButton()}
      </div>
      {@render mediaContent()}
    {:else}
      {@render contents()}
    {/if}
  </dialog>
{:else}
  <aside class="preview preview-drawer" bind:this={panel} aria-labelledby={titleId}>
    {@render contents()}
  </aside>
{/if}

<style>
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

  iframe {
    display: block;
    width: 100%;
    height: 100%;
    min-height: 18rem;
    border: 0;
    background: #fff;
  }

  .details { display: grid; flex: none; gap: 0.55rem; margin: 0; padding: 1rem; border-bottom: 1px solid var(--drive-border, #dce2db); }
  .details div { display: grid; grid-template-columns: 4.5rem minmax(0, 1fr); gap: 0.5rem; }
  dt { color: var(--drive-muted, #55665d); }
  dd { margin: 0; overflow-wrap: anywhere; }
  button:disabled { opacity: 0.5; cursor: default; }

  @media (max-width: 630px) {
    .preview-drawer { position: fixed; inset: 3rem 0 0 auto; z-index: 25; width: min(25rem, calc(100vw - 1rem)); min-width: 0; max-height: none; box-shadow: -12px 0 36px var(--drive-shadow, #182a2029); }
    .photo-fullscreen[open] { grid-template-columns: minmax(0, 1fr); }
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
