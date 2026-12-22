<script lang="ts">
  import { tick, untrack } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { CanvasMenuTarget, EntryMenuTarget } from './EntryMenu.svelte';
  import { searchableFileTypes } from './file-types';
  import Icon from './Icon.svelte';
  import GifTile from './GifTile.svelte';
  import VideoHoverPreview from './VideoHoverPreview.svelte';
  import type { ContentLoader } from './preview';
  import PhotoDateScrollbar from './PhotoDateScrollbar.svelte';
  import { formatPhotoDate, layoutPhotos, photoRowAt, type PhotoDay } from './photo-layout';
  import { isGif, thumbnailMedia, type GifPlayback, type ThumbnailImage } from './thumbnail-frame';

  type ThumbnailLoader = (entry: Entry, signal: AbortSignal) => Promise<ThumbnailImage | null>;
  type Props = {
    entries: readonly Entry[];
    view: 'list' | 'grid';
    selected: ReadonlySet<string>;
    favorites: ReadonlySet<string>;
    onOpen: (entry: Entry) => void;
    openWithOneClick?: boolean;
    selectionMode?: boolean;
    onInspect?: (entry: Entry) => void;
    onSelectionChange?: (ids: ReadonlySet<string>, anchor?: string) => void;
    onContext?: (target: EntryMenuTarget) => void;
    onCanvasContext?: (target: CanvasMenuTarget) => void;
    onSelect: (entry: Entry, event: MouseEvent | KeyboardEvent) => void;
    onFavorite?: (entry: Entry) => void;
    onMoveDrop: (target: Entry, ids: string[]) => void;
    onUploadDrop: (files: File[], target?: Entry) => void;
    onLoadMore: () => void;
    hasMore: boolean;
    loadingMore: boolean;
    resetKey: string;
    listLabel?: string;
    readOnly?: boolean;
    autoLoad?: boolean;
    photoDays?: readonly PhotoDay[];
    canSelectDays?: boolean;
    orderedThumbnails?: boolean;
    loadThumbnail?: ThumbnailLoader;
    loadContent?: ContentLoader;
    gifPlayback?: GifPlayback;
    videoHoverPreview?: boolean;
  };

  let {
    entries, view, selected, favorites, onOpen, onSelect, onFavorite,
    onMoveDrop, onUploadDrop, onLoadMore, hasMore, loadingMore, resetKey,
    readOnly = false, autoLoad = true, loadThumbnail, loadContent, gifPlayback = 'off', videoHoverPreview = false, openWithOneClick = false,
    onInspect = onOpen, onSelectionChange, onContext, onCanvasContext,
    listLabel = 'Files and folders', photoDays, canSelectDays = false, orderedThumbnails = true, selectionMode = false
  }: Props = $props();

  const OVERSCAN = 4;
  const LIST_ROW = 46;
  const GRID_ROW = 146;
  const GRID_COLUMN = 170;
  const DRAG_FORMAT = 'application/x-arcdos-entry-ids';
  const MAX_BUFFER_THUMBNAILS_PER_SIDE = 64;
  const MAX_CACHED_THUMBNAILS = 256;
  const PHOTO_PREFETCH = 12;
  const MAX_THUMBNAIL_BYTES = 48 * 1024 * 1024;
  const THUMBNAIL_TIMEOUT_MS = 15_000;
  const dateFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium' });
  const sizes = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB'];
  const rasterImage = /\.(?:png|jpe?g|gif|webp|avif|bmp|ico)$/i;
  const videoExtensions = new Set(searchableFileTypes.find((type) => type.id === 'video')?.extensions);
  const viewportId = $props.id();

  let viewport = $state<HTMLDivElement>(null!);
  let viewportWidth = $state(0);
  let viewportHeight = $state(0);
  let scrollTop = $state(0);
  let dropId = $state<string | null>(null);
  let hoveredVideo = $state<string>();
  let draggedIds: string[] = [];
  let autoRequestedLength = -1;
  type Rectangle = { left: number; top: number; width: number; height: number };
  let marquee = $state<Rectangle | null>(null);
  let gesture: { pointerId: number; x: number; y: number; clientX: number; clientY: number;
    base: ReadonlySet<string>; moved: boolean; entry?: Entry } | undefined;
  let selectionFrame: number | undefined;

  const grouped = $derived(photoDays !== undefined);
  const mosaic = $derived(grouped && view === 'grid');
  const photoAspects = new SvelteMap<string, { revision: string; ratio: number }>();
  let photoAspectVersion = $state(0);
  let photoAspectFrame: number | undefined;
  const photoLayout = $derived.by(() => {
    void photoAspectVersion;
    const groups = photoDays ?? [];
    const width = viewportWidth;
    const items = entries;
    const loader = loadThumbnail;
    const listRowHeight = view === 'list' ? LIST_ROW : undefined;
    return untrack(() => layoutPhotos(groups, width, (index) => {
      const entry = items[index];
      const known = photoAspects.get(entry.entryId);
      if (known?.revision === entry.revision) return known.ratio;
      if (!loader || !thumbnailMedia(entry)) return fallbackAspect(entry);
    }, listRowHeight));
  });
  let columns = $derived(view === 'grid' ? Math.max(1, Math.floor(viewportWidth / GRID_COLUMN)) : 1);
  let rowHeight = $derived(view === 'grid' ? GRID_ROW : LIST_ROW);
  let rows = $derived(grouped ? photoLayout.rows.length : Math.ceil(entries.length / columns));
  let totalHeight = $derived(grouped ? photoLayout.height : rows * rowHeight);
  let firstVisibleRow = $derived(grouped ? photoRowAt(photoLayout.rows, scrollTop)
    : Math.min(Math.max(0, rows - 1), Math.floor(scrollTop / rowHeight)));
  let afterVisibleRow = $derived(grouped ? photoRowAt(photoLayout.rows, scrollTop + viewportHeight) + 1
    : Math.ceil((scrollTop + viewportHeight) / rowHeight));
  let firstRow = $derived(Math.max(0, firstVisibleRow - OVERSCAN));
  let firstIndex = $derived(indexAtRow(firstRow));
  let rendered = $derived(entries.slice(firstIndex, indexAtRow(afterVisibleRow + OVERSCAN)));
  const firstThumbnailBufferRow = $derived(rowAtOffset(Math.max(0, scrollTop - viewportHeight)));
  const lastThumbnailBufferRow = $derived(rowAtOffset(scrollTop + 2 * viewportHeight));
  const nearPhotoFrontier = $derived(scrollTop + 3 * viewportHeight >= totalHeight);

  function rowAtOffset(offset: number) {
    return grouped ? photoRowAt(photoLayout.rows, offset) : Math.floor(offset / rowHeight);
  }

  function indexAtRow(row: number) {
    return grouped ? photoLayout.rows[row]?.start ?? photoLayout.tiles.length : row * columns;
  }

  function daySelection(day: PhotoDay) {
    if (!selected.size) return false;
    const first = selected.has(entries[day.start].entryId);
    for (let index = day.start + 1; index < day.end; index++) {
      if (selected.has(entries[index].entryId) !== first) return 'mixed';
    }
    return first;
  }

  function toggleDay(day: PhotoDay, checked: boolean) {
    const next = new SvelteSet(selected);
    for (let index = day.start; index < day.end; index++) {
      const { entryId } = entries[index];
      if (checked) next.add(entryId);
      else next.delete(entryId);
    }
    onSelectionChange?.(next, checked ? entries[day.start].entryId : undefined);
  }

  function isMovie(entry: Entry) {
    return videoExtensions.has(entry.name.slice(entry.name.lastIndexOf('.') + 1).toLowerCase());
  }

  function fallbackAspect(entry: Entry) {
    return isMovie(entry) ? 16 / 9 : 4 / 3;
  }

  $effect(() => {
    // Navigation and view changes reset the scroll position. Appended pages preserve it.
    void resetKey;
    void view;
    if (viewport) viewport.scrollTop = 0;
    scrollTop = 0;
    dropId = null;
    hoveredVideo = undefined;
    autoRequestedLength = -1;
    stopSelection();
    return stopSelection;
  });

  $effect(() => {
    if (!videoHoverPreview || selectionMode) hoveredVideo = undefined;
  });

  $effect(() => {
    if (
      !autoLoad || !hasMore || loadingMore || !entries.length || !viewportHeight ||
      scrollTop + viewportHeight < totalHeight - 2 * rowHeight ||
      autoRequestedLength === entries.length
    ) return;
    // Keep the explicit button available if a page fails or the active filter adds no rows.
    autoRequestedLength = entries.length;
    untrack(onLoadMore);
  });

  function loadNextPage() {
    autoRequestedLength = entries.length;
    onLoadMore();
  }

  function entryIcon(entry: Entry): string {
    if (entry.kind === EntryKind.DIRECTORY) return 'folder';
    const name = entry.name;
    if (rasterImage.test(name)) return 'image';
    if (/\.pdf$/i.test(name)) return 'pdf';
    if (/\.(?:mp4|webm|mov|mkv|avi)$/i.test(name)) return 'video';
    if (/\.(?:mp3|wav|m4a|ogg|flac)$/i.test(name)) return 'audio';
    if (/\.(?:zip|rar|7z|gz|tar)$/i.test(name)) return 'archive';
    if (/\.(?:txt|md|csv|json|xml|log|ts|js|rs|html|css|py|toml|ya?ml)$/i.test(name)) return 'text';
    return 'file';
  }

  function sizeLabel(entry: Entry): string {
    if (entry.kind === EntryKind.DIRECTORY) return '—';
    const bytes = Number(entry.sizeBytes);
    const unit = bytes ? Math.min(Math.floor(Math.log(bytes) / Math.log(1024)), sizes.length - 1) : 0;
    const count = bytes / 1024 ** unit;
    return `${count.toLocaleString(undefined, { maximumFractionDigits: unit ? 1 : 0 })} ${sizes[unit]}`;
  }

  function dateLabel(entry: Entry): string {
    if (!entry.modifiedAt) return '—';
    const date = new Date(Number(entry.modifiedAt.seconds) * 1000);
    return Number.isNaN(date.valueOf()) ? '—' : dateFormat.format(date);
  }

  function openOrSelect(entry: Entry, event: MouseEvent) {
    if (selectionMode) {
      onSelect(entry, event);
      return;
    }
    if (event.ctrlKey || event.metaKey || event.shiftKey) onSelect(entry, event);
    else {
      if (openWithOneClick && event.detail > 1) return;
      onSelectionChange?.(new Set([entry.entryId]), entry.entryId);
      if (openWithOneClick) onOpen(entry);
      else if (!grouped && entry.kind !== EntryKind.DIRECTORY) onInspect(entry);
    }
  }

  function beginSelection(event: PointerEvent) {
    if (!onSelectionChange || event.button !== 0 || event.pointerType === 'touch' ||
        (event.target instanceof Element && event.target.closest('button, input, label, a, select, textarea'))) return;
    const bounds = viewport.getBoundingClientRect();
    const row = event.target instanceof Element ? event.target.closest<HTMLElement>('[data-entry-index]') : null;
    gesture = { pointerId: event.pointerId, x: event.clientX - bounds.left + viewport.scrollLeft,
      y: event.clientY - bounds.top + viewport.scrollTop, clientX: event.clientX, clientY: event.clientY,
      base: event.ctrlKey || event.metaKey || event.shiftKey ? new Set(selected) : new Set(), moved: false,
      entry: row ? entries[Number(row.dataset.entryIndex)] : undefined };
    viewport.setPointerCapture(event.pointerId);
    event.preventDefault();
    selectionFrame = requestAnimationFrame(scrollSelection);
  }

  function updateSelection(event: PointerEvent) {
    if (!gesture || gesture.pointerId !== event.pointerId) return;
    gesture.clientX = event.clientX;
    gesture.clientY = event.clientY;
    applySelection();
  }

  function applySelection() {
    if (!gesture) return;
    const bounds = viewport.getBoundingClientRect();
    const x = Math.max(0, Math.min(viewport.clientWidth, gesture.clientX - bounds.left)) + viewport.scrollLeft;
    const y = Math.max(0, Math.min(viewport.clientHeight, gesture.clientY - bounds.top)) + viewport.scrollTop;
    if (!gesture.moved && Math.hypot(x - gesture.x, y - gesture.y) < 4) return;
    gesture.moved = true;
    const box = { left: Math.min(x, gesture.x), top: Math.min(y, gesture.y),
      width: Math.abs(x - gesture.x), height: Math.abs(y - gesture.y) };
    marquee = box;
    const next = new SvelteSet(gesture.base);
    if (grouped) {
      const { rows, tiles } = photoLayout;
      const last = photoRowAt(rows, box.top + box.height);
      for (let index = photoRowAt(rows, box.top); index <= last; index++) {
        const row = rows[index];
        if (!row || box.top >= row.top + row.height || box.top + box.height <= row.top) continue;
        for (let item = row.start; item < row.end; item++) {
          const { left, width } = tiles[item];
          if (box.left < left + width && box.left + box.width > left) next.add(entries[item].entryId);
        }
      }
      onSelectionChange?.(next);
      return;
    }
    const first = Math.max(0, Math.floor(box.top / rowHeight));
    const last = Math.min(rows - 1, Math.floor((box.top + box.height) / rowHeight));
    const windowElement = viewport.querySelector<HTMLElement>('.entry-window');
    const firstItem = viewport.querySelector<HTMLElement>('.entry-item');
    const padding = view === 'grid' && windowElement ? parseFloat(getComputedStyle(windowElement).paddingLeft) || 0 : 0;
    const cellWidth = (viewport.clientWidth - 2 * padding) / columns;
    const margin = view === 'grid' && firstItem ? parseFloat(getComputedStyle(firstItem).marginLeft) || 0 : 0;
    for (let row = first; row <= last; row++) {
      for (let column = 0; column < columns; column++) {
        const entry = entries[row * columns + column];
        if (!entry) continue;
        const left = padding + column * cellWidth + margin;
        const top = row * rowHeight + margin;
        if (box.left < left + cellWidth - 2 * margin && box.left + box.width > left &&
            box.top < top + rowHeight - 2 * margin && box.top + box.height > top) next.add(entry.entryId);
      }
    }
    onSelectionChange?.(next);
  }

  function scrollSelection() {
    if (!gesture) return;
    const bounds = viewport.getBoundingClientRect();
    const offset = gesture.clientY - bounds.top;
    const delta = offset < 28 ? -12 : offset > viewport.clientHeight - 28 ? 12 : 0;
    if (delta) {
      viewport.scrollTop += delta;
      scrollTop = viewport.scrollTop;
      applySelection();
    }
    selectionFrame = requestAnimationFrame(scrollSelection);
  }

  function stopSelection() {
    const previous = gesture;
    gesture = undefined;
    marquee = null;
    if (selectionFrame !== undefined) cancelAnimationFrame(selectionFrame);
    selectionFrame = undefined;
    if (previous && viewport?.hasPointerCapture(previous.pointerId)) viewport.releasePointerCapture(previous.pointerId);
  }

  function finishSelection(event: PointerEvent) {
    if (!gesture || gesture.pointerId !== event.pointerId) return;
    if (!gesture.moved) {
      if (gesture.entry) openOrSelect(gesture.entry, event);
      else onSelectionChange?.(gesture.base);
    }
    stopSelection();
  }

  function contextMenu(entry: Entry, event: MouseEvent & { currentTarget: HTMLLIElement }) {
    const anchor = event.currentTarget.querySelector<HTMLButtonElement>('.entry-name');
    if (!onContext || !anchor) return;
    event.preventDefault();
    onContext({ entry, anchor, point: { x: event.clientX, y: event.clientY } });
  }

  function canvasContextMenu(event: KeyboardEvent) {
    if (readOnly || !onCanvasContext || event.defaultPrevented) return;
    if (event.target instanceof Element && event.target.closest('[data-entry-index]')) return;
    if (event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
    event.preventDefault();
    const bounds = viewport.getBoundingClientRect();
    onCanvasContext({ anchor: viewport, point: { x: bounds.left + 4, y: bounds.top + 4 } });
  }

  async function navigateKey(index: number, entry: Entry, event: KeyboardEvent & { currentTarget: HTMLButtonElement }) {
    if (onContext && (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10'))) {
      event.preventDefault();
      onContext({ entry, anchor: event.currentTarget });
      return;
    }
    if (event.key === 'Enter' || event.key === ' ') {
      event.preventDefault();
      if (event.key === ' ' || selectionMode) onSelect(entry, event);
      else onOpen(entry);
      return;
    }
    const jump = Math.max(columns, Math.floor(viewportHeight / rowHeight) * columns);
    let target: number;
    switch (event.key) {
      case 'ArrowDown': target = grouped ? moveInPhotos(index, 1, false) : index + columns; break;
      case 'ArrowUp': target = grouped ? moveInPhotos(index, -1, false) : index - columns; break;
      case 'ArrowRight': if (view === 'list') return; target = index + 1; break;
      case 'ArrowLeft': if (view === 'list') return; target = index - 1; break;
      case 'PageDown': target = grouped ? moveInPhotos(index, 1, true) : index + jump; break;
      case 'PageUp': target = grouped ? moveInPhotos(index, -1, true) : index - jump; break;
      case 'Home': target = 0; break;
      case 'End': target = entries.length - 1; break;
      default: return;
    }
    event.preventDefault();
    target = Math.min((grouped ? photoLayout.tiles.length : entries.length) - 1, Math.max(0, target));
    if (event.shiftKey && target !== index) onSelect(entries[target], event);
    const row = grouped ? photoLayout.rows[photoLayout.tiles[target].row] : null;
    const top = row?.top ?? Math.floor(target / columns) * rowHeight;
    const bottom = top + (row?.height ?? rowHeight);
    if (top < viewport.scrollTop) viewport.scrollTop = top;
    else if (bottom > viewport.scrollTop + viewportHeight) {
      viewport.scrollTop = bottom - viewportHeight;
    }
    scrollTop = viewport.scrollTop;
    await tick();
    viewport?.querySelector<HTMLButtonElement>(`[data-entry-index="${target}"] .entry-name`)
      ?.focus({ preventScroll: true });
  }

  function moveInPhotos(index: number, direction: number, page: boolean) {
    const { rows, tiles } = photoLayout;
    const from = tiles[index];
    const to = page ? photoRowAt(rows, rows[from.row].top + direction * viewportHeight)
      : Math.max(0, Math.min(rows.length - 1, from.row + direction));
    const center = from.left + from.width / 2;
    let nearest = rows[to].start;
    let distance = Infinity;
    for (let item = rows[to].start; item < rows[to].end; item++) {
      const tile = tiles[item];
      const delta = Math.abs(tile.left + tile.width / 2 - center);
      if (delta < distance) {
        distance = delta;
        nearest = item;
      }
    }
    return nearest;
  }

  function beginDrag(entry: Entry, event: DragEvent) {
    if (!event.dataTransfer || readOnly || entry.trashed) {
      event.preventDefault();
      return;
    }
    draggedIds = selected.has(entry.entryId) ? [...selected] : [entry.entryId];
    event.dataTransfer.setData(DRAG_FORMAT, 'entries');
    event.dataTransfer.effectAllowed = 'move';
  }

  function endDrag() {
    draggedIds = [];
    dropId = null;
  }

  function folderTarget(event: DragEvent): Entry | undefined {
    if (!(event.target instanceof Element)) return;
    const row = event.target.closest<HTMLElement>('[data-entry-index]');
    const index = row ? Number(row.dataset.entryIndex) : -1;
    const entry = entries[index];
    return entry?.kind === EntryKind.DIRECTORY && !entry.trashed ? entry : undefined;
  }

  function dragOver(event: DragEvent) {
    if (!event.dataTransfer) return;
    const externalFiles = event.dataTransfer.types.includes('Files');
    const target = folderTarget(event);
    const move = target && draggedIds.length > 0 && !draggedIds.includes(target.entryId);
    if (externalFiles || move) event.preventDefault();
    if (readOnly || (!externalFiles && !move)) {
      dropId = null;
      return;
    }
    event.dataTransfer.dropEffect = externalFiles ? 'copy' : 'move';
    dropId = target?.entryId ?? '';
  }

  function dragLeave(event: DragEvent) {
    if (!(event.relatedTarget instanceof Node) || !viewport.contains(event.relatedTarget)) {
      dropId = null;
    }
  }

  function drop(event: DragEvent) {
    const transfer = event.dataTransfer;
    const target = folderTarget(event);
    const externalFiles = transfer?.types.includes('Files');
    if (externalFiles || draggedIds.length) event.preventDefault();
    if (!readOnly && transfer?.files.length) onUploadDrop(Array.from(transfer.files), target);
    else if (!readOnly && target && draggedIds.length && !draggedIds.includes(target.entryId)) {
      onMoveDrop(target, draggedIds);
    }
    endDrag();
  }

  type Thumbnail = { url: string; bytes: number };
  const thumbnails = new SvelteMap<string, Thumbnail | null>();
  const thumbnailRecency = new SvelteSet<string>();
  const thumbnailRequests = new SvelteMap<string, AbortController>();
  let thumbnailBytes = 0;
  let desiredThumbnails = new SvelteMap<string, Entry>();
  let activeLoader: ThumbnailLoader | undefined;
  let thumbnailConcurrency = 1;

  function thumbnailKey(entry: Entry) {
    return `${entry.entryId}:${entry.revision}`;
  }

  function forgetThumbnail(key: string) {
    const thumbnail = thumbnails.get(key);
    if (thumbnail) {
      URL.revokeObjectURL(thumbnail.url);
      thumbnailBytes -= thumbnail.bytes;
    }
    thumbnails.delete(key);
    thumbnailRecency.delete(key);
  }

  function touchThumbnail(key: string) {
    thumbnailRecency.delete(key);
    thumbnailRecency.add(key);
  }

  function trimThumbnails() {
    // Keep the viewport and its buffer intact, even when a large viewport exceeds the idle cache budget.
    for (const key of thumbnailRecency) {
      if (thumbnails.size <= MAX_CACHED_THUMBNAILS && thumbnailBytes <= MAX_THUMBNAIL_BYTES) break;
      if (!desiredThumbnails.has(key)) forgetThumbnail(key);
    }
  }

  async function rememberThumbnail(key: string, entry: Entry, image: ThumbnailImage | null,
    signal: AbortSignal, decodeFirst: boolean) {
    if (signal.aborted) return;
    let thumbnail: Thumbnail | null = image && {
      url: URL.createObjectURL(image.blob), bytes: image.blob.size
    };
    if (thumbnail && decodeFirst) {
      // Only publish the thumbnail once the browser can paint it.
      const frame = new Image();
      frame.src = thumbnail.url;
      try {
        await frame.decode();
      } catch {
        URL.revokeObjectURL(thumbnail.url);
        thumbnail = null;
      }
    }
    if (signal.aborted) {
      if (thumbnail) URL.revokeObjectURL(thumbnail.url);
      return;
    }
    if (grouped && photoAspects.get(entry.entryId)?.revision !== entry.revision) {
      const ratio = image && thumbnail && Number.isFinite(image.aspectRatio) && image.aspectRatio > 0
        ? image.aspectRatio : fallbackAspect(entry);
      photoAspects.set(entry.entryId, { revision: entry.revision, ratio });
      photoAspectFrame ??= requestAnimationFrame(() => {
        photoAspectFrame = undefined;
        photoAspectVersion += 1;
      });
    }
    thumbnails.set(key, thumbnail);
    thumbnailBytes += thumbnail?.bytes ?? 0;
    touchThumbnail(key);
    trimThumbnails();
  }

  function scheduleThumbnails() {
    const loader = activeLoader;
    if (!loader) return;
    const decodeFirst = mosaic || thumbnailConcurrency === 1;
    for (const [key, entry] of desiredThumbnails) {
      if (thumbnailRequests.size >= thumbnailConcurrency) break;
      if (thumbnails.has(key) || thumbnailRequests.has(key)) continue;
      const controller = new AbortController();
      const signal = AbortSignal.any([controller.signal, AbortSignal.timeout(THUMBNAIL_TIMEOUT_MS)]);
      thumbnailRequests.set(key, controller);
      void loader(entry, signal).catch(() => null)
        .then((image) => rememberThumbnail(key, entry, image, controller.signal, decodeFirst))
        .finally(() => {
          thumbnailRequests.delete(key);
          scheduleThumbnails();
        });
    }
  }

  function clearThumbnails() {
    desiredThumbnails.clear();
    for (const controller of thumbnailRequests.values()) controller.abort();
    for (const key of thumbnails.keys()) forgetThumbnail(key);
  }

  $effect(() => {
    const loader = loadThumbnail;
    const inOrder = orderedThumbnails;
    const loadingGrid = view === 'grid' && viewportHeight > 0;
    const galleryGrid = loadingGrid && mosaic;
    const first = loadingGrid ? indexAtRow(firstVisibleRow) : 0;
    const end = loadingGrid ? indexAtRow(afterVisibleRow) : 0;
    const visible = loadingGrid ? entries.slice(first, end).filter(thumbnailMedia) : [];
    const ahead = loadingGrid ? entries.slice(end, indexAtRow(lastThumbnailBufferRow + 1))
      .filter(thumbnailMedia).slice(0, MAX_BUFFER_THUMBNAILS_PER_SIDE) : [];
    const behind = loadingGrid ? entries.slice(indexAtRow(firstThumbnailBufferRow), first)
      .filter(thumbnailMedia).slice(-MAX_BUFFER_THUMBNAILS_PER_SIDE).reverse() : [];
    const nextIndex = galleryGrid ? photoLayout.nextIndex : entries.length;
    const prefetch = galleryGrid && nearPhotoFrontier
      ? entries.slice(nextIndex, nextIndex + PHOTO_PREFETCH)
      : [];
    untrack(() => {
      if (activeLoader !== loader) clearThumbnails();
      activeLoader = loader;
      thumbnailConcurrency = inOrder ? 1 : 3;
      desiredThumbnails = new SvelteMap([...visible, ...prefetch.filter(thumbnailMedia), ...ahead, ...behind]
        .map((entry) => [thumbnailKey(entry), entry] as const));
      for (const entry of visible) {
        const key = thumbnailKey(entry);
        if (thumbnails.has(key)) touchThumbnail(key);
      }
      for (const [key, controller] of thumbnailRequests) {
        if (!desiredThumbnails.has(key)) controller.abort();
      }
      trimThumbnails();
      scheduleThumbnails();
    });
  });

  $effect(() => () => {
    activeLoader = undefined;
    if (photoAspectFrame !== undefined) cancelAnimationFrame(photoAspectFrame);
    clearThumbnails();
  });
</script>

<div class="entries">
  {#if view === 'list' && entries.length}
    <div class="entry-header" class:grouped-header={grouped} aria-hidden="true">
      <span>Name</span>
      <span class="modified">Modified</span>
      <span class="size">Size</span>
      <span></span>
    </div>
  {/if}

  <div class="entry-scroll-area" class:with-photo-scrollbar={grouped}>
  <!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (The scrollable canvas is the keyboard anchor for its context menu.) -->
  <div
    class="entry-viewport"
    class:drop-zone={dropId === ''}
    class:selecting={marquee !== null}
    role="region"
    id={viewportId}
    aria-label="File entries"
    tabindex={onCanvasContext && !readOnly ? 0 : undefined}
    aria-keyshortcuts={onCanvasContext && !readOnly ? 'Shift+F10 ContextMenu' : undefined}
    bind:this={viewport}
    bind:clientHeight={viewportHeight}
    bind:clientWidth={viewportWidth}
    onscroll={() => { scrollTop = viewport.scrollTop; }}
    ondragover={dragOver}
    ondragleave={dragLeave}
    ondrop={drop}
    onpointerdown={beginSelection}
    onpointermove={updateSelection}
    onpointerup={finishSelection}
    onpointercancel={stopSelection}
    onlostpointercapture={stopSelection}
    onkeydown={canvasContextMenu}
  >
    <div class="entry-space" style:height={`${totalHeight}px`}>
      {#if mosaic && entries.length && viewportWidth && !rows}
        <p class="thumbnail-status" role="status">Loading thumbnails…</p>
      {/if}
      {#if marquee}
        <div class="selection-rectangle" aria-hidden="true" style:left={`${marquee.left}px`}
          style:top={`${marquee.top}px`} style:width={`${marquee.width}px`} style:height={`${marquee.height}px`}></div>
      {/if}
      <ul
        class:grid-view={view === 'grid' && !mosaic}
        class:list-view={view === 'list'}
        class:photo-view={mosaic}
        class:grouped-view={grouped}
        class="entry-window"
        aria-label={listLabel}
        style:top={grouped ? '0px' : `${firstRow * rowHeight}px`}
        style:--entry-columns={columns}
        style:--entry-height={`${rowHeight}px`}
      >
        {#each rendered as entry, offset (entry.entryId)}
          {@const index = firstIndex + offset}
          {@const marked = selected.has(entry.entryId)}
          {@const favorite = favorites.has(entry.entryId)}
          {@const icon = entryIcon(entry)}
          {@const thumbnailKeyForEntry = thumbnailKey(entry)}
          {@const thumbnail = view === 'grid' ? thumbnails.get(thumbnailKeyForEntry) : null}
          {@const media = view === 'grid' ? thumbnailMedia(entry) : undefined}
          {@const waitingForThumbnail = thumbnail === undefined && Boolean(loadThumbnail && media)}
          {@const hoverVideoType = videoHoverPreview && !selectionMode && media?.kind === 'video' ? media.type : undefined}
          {@const tile = grouped ? photoLayout.tiles[index] : undefined}
          {@const photoRow = tile ? photoLayout.rows[tile.row] : undefined}
          {@const movie = mosaic && isMovie(entry)}
          {#if photoRow?.day && photoRow.start === index}
            {@const day = photoRow.day}
            {@const label = formatPhotoDate(day.date)}
            {@const state = daySelection(day)}
            <li class="photo-day" role="presentation" style:top={`${day.top}px`} style:height={`${photoRow.top - day.top}px`}>
              <label>
                <input type="checkbox" data-select-photo-day
                  aria-label={day.date ? `Select day ${label}` : 'Select items with unknown dates'}
                  checked={state === true} indeterminate={state === 'mixed'} disabled={!canSelectDays || !onSelectionChange}
                  onchange={(event) => toggleDay(day, event.currentTarget.checked)} />
                <span>{label}</span>
              </label>
            </li>
          {/if}
          <li
            class="entry-item"
            class:marked
            class:media-tile={!mosaic && Boolean(thumbnail || waitingForThumbnail)}
            class:drop-target={dropId === entry.entryId}
            style:left={tile ? `${tile.left}px` : undefined}
            style:top={photoRow ? `${photoRow.top}px` : undefined}
            style:width={tile ? `${tile.width}px` : undefined}
            style:height={photoRow ? `${photoRow.height}px` : undefined}
            data-entry-index={index}
            aria-posinset={index + 1}
            aria-setsize={hasMore ? -1 : entries.length}
            oncontextmenu={(event) => contextMenu(entry, event)}
          >
            <button
              type="button"
              class="entry-name"
              aria-label={entry.name}
              aria-describedby={entry.hidden ? `entry-hidden-${entry.entryId}` : undefined}
              aria-pressed={marked}
              aria-haspopup={onContext ? 'menu' : undefined}
              title={mosaic ? undefined : entry.name}
              draggable={!selectionMode && !readOnly && !entry.trashed}
              ondragstart={(event) => beginDrag(entry, event)}
              ondragend={endDrag}
              onpointerenter={hoverVideoType ? (event) => {
                if (event.pointerType !== 'touch' && !event.buttons) hoveredVideo = thumbnailKeyForEntry;
              } : undefined}
              onpointerleave={hoverVideoType ? () => {
                if (hoveredVideo === thumbnailKeyForEntry) hoveredVideo = undefined;
              } : undefined}
              onpointerdown={hoverVideoType ? () => { hoveredVideo = undefined; } : undefined}
              onclick={(event) => { hoveredVideo = undefined; openOrSelect(entry, event); }}
              ondblclick={openWithOneClick || selectionMode ? undefined : (event) => {
                if (!event.ctrlKey && !event.metaKey && !event.shiftKey) onOpen(entry);
              }}
              onkeydown={(event) => { hoveredVideo = undefined; void navigateKey(index, entry, event); }}
            >
              <span class="entry-icon" class:folder-icon={icon === 'folder'} class:image-icon={icon === 'image'}
                class:pdf-thumbnail={icon === 'pdf' && !!thumbnail}
                class:waiting-for-thumbnail={waitingForThumbnail}>
                {#if thumbnail && loadContent && gifPlayback !== 'off' && isGif(entry.name)}
                  <GifTile {entry} still={thumbnail.url} mode={gifPlayback} load={loadContent} contain={mosaic} />
                {:else if thumbnail}
                  <img src={thumbnail.url} alt="" draggable="false" decoding="async" />
                {:else if !waitingForThumbnail && !movie}
                  <Icon name={icon} size={view === 'grid' ? 33 : 18} />
                {/if}
                {#if hoverVideoType && loadContent && !waitingForThumbnail && hoveredVideo === thumbnailKeyForEntry}
                  <VideoHoverPreview {entry} type={hoverVideoType} load={loadContent} contain={mosaic} />
                {/if}
              </span>
              {#if movie && !waitingForThumbnail}<span class="entry-play" aria-hidden="true"></span>{/if}
              {#if selectionMode}
                <span class="entry-selection" aria-hidden="true">
                  {#if marked}<Icon name="check" size={14} />{/if}
                </span>
              {/if}
              {#if !mosaic || entry.hidden}
                <span class="entry-title-line" class:photo-hidden={mosaic}>
                  {#if !mosaic}<span class="entry-title">{entry.name}</span>{/if}
                  {#if entry.hidden}
                    <span class="entry-hidden" title="Hidden">
                      <Icon name="lock" size={13} />
                      <span class="drive-sr-only" id={`entry-hidden-${entry.entryId}`}>Hidden</span>
                    </span>
                  {/if}
                </span>
              {/if}
            </button>
            <span class="modified" title={dateLabel(entry)}>{dateLabel(entry)}</span>
            <span class="size">{sizeLabel(entry)}</span>
            {#if !grouped && view === 'list' && onFavorite}<button
              type="button"
              class="entry-star"
              aria-label={favorite ? `Unfavorite ${entry.name}` : `Favorite ${entry.name}`}
              aria-pressed={favorite}
              title={favorite ? 'Remove from favorites' : 'Add to favorites'}
              onclick={() => onFavorite?.(entry)}
            >
              <Icon name="star" size={16} filled={favorite} />
            </button>{/if}
          </li>
        {/each}
      </ul>
    </div>
  </div>
  {#if grouped}
    <PhotoDateScrollbar {viewport} markers={photoLayout.markers} {scrollTop} {viewportHeight} contentHeight={totalHeight} />
  {/if}
  </div>

  {#if hasMore || loadingMore}
    <div class="entry-pagination">
      <button type="button" disabled={loadingMore} onclick={loadNextPage}>
        {loadingMore ? 'Loading…' : 'Load more'}
      </button>
    </div>
  {/if}
</div>

<style>
  .entries {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    color: var(--drive-text, #24302a);
    font-size: 0.85rem;
    container-type: inline-size;
  }

  .entry-header, .list-view .entry-item {
    display: grid;
    grid-template-columns: minmax(0, 1fr) 8.5rem 5rem 2.25rem;
    align-items: center;
    column-gap: 0.65rem;
    padding-inline: 0.4rem 0.6rem;
  }

  .entry-header {
    overflow: hidden;
    scrollbar-gutter: stable;
    min-height: 2rem;
    border-bottom: 1px solid var(--drive-border, #dfe7de);
    color: var(--drive-muted, #5a6860);
    font-size: 0.73rem;
    font-weight: 650;
  }

  .entry-header .size, .list-view .size { text-align: right; }
  .entry-header.grouped-header { padding-inline-end: calc(0.6rem + 24px); scrollbar-gutter: auto; }

  .entry-scroll-area { position: relative; display: flex; flex: 1; min-height: 0; }
  .with-photo-scrollbar { padding-inline-end: 24px; }
  .with-photo-scrollbar .entry-viewport { scrollbar-width: none; scrollbar-gutter: auto; }

  .entry-viewport {
    position: relative;
    flex: 1;
    min-height: 0;
    overflow: auto;
    scrollbar-gutter: stable;
    overscroll-behavior: contain;
  }
  .entry-viewport:focus-visible { outline: 2px solid var(--drive-accent); outline-offset: -2px; }

  .entry-viewport.drop-zone {
    background: var(--drive-selected, #e8f2eb);
    box-shadow: inset 0 0 0 2px var(--drive-accent, #3b6e52);
  }

  .entry-space { position: relative; min-height: 100%; }
  .thumbnail-status { margin: 0; padding: 1rem; color: var(--drive-muted); }
  .entry-viewport.selecting { user-select: none; }
  .selection-rectangle {
    position: absolute;
    z-index: 4;
    box-sizing: border-box;
    border: 1px solid var(--drive-accent, #3b6e52);
    background: color-mix(in srgb, var(--drive-accent, #3b6e52) 15%, transparent);
    pointer-events: none;
  }

  .entry-window {
    position: absolute;
    inset-inline: 0;
    margin: 0;
    padding: 0;
    list-style: none;
  }

  .entry-item {
    box-sizing: border-box;
    min-width: 0;
    min-height: 0;
    border: 1px solid transparent;
  }

  .list-view .entry-item {
    height: var(--entry-height);
    border-bottom-color: var(--drive-border, #e4eae3);
  }

  .entry-item:hover { background: var(--drive-hover, #f1f5ef); }
  .entry-item.marked { background: var(--drive-selected, #e8f2eb); }
  .entry-item.drop-target { border-color: var(--drive-accent, #3b6e52); background: var(--drive-selected, #e8f2eb); }

  .entry-item button, .entry-pagination button {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    box-sizing: border-box;
    border: 1px solid transparent;
    border-radius: 0.4rem;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .entry-item button:focus-visible, .entry-pagination button:focus-visible {
    outline: 2px solid var(--drive-accent, #3b6e52);
    outline-offset: 2px;
  }

  .entry-star {
    width: 2.1rem;
    height: 2.1rem;
    padding: 0;
    color: var(--drive-muted, #65736a);
  }

  .entry-star:hover { background: var(--drive-control-hover, #dce9df); }
  .entry-star[aria-pressed='true'] { color: var(--drive-star, #8f6120); }

  .entry-item .entry-name {
    min-width: 0;
    height: 2.1rem;
    justify-content: flex-start;
    gap: 0.55rem;
    padding: 0;
    font-weight: 550;
    text-align: left;
    touch-action: manipulation;
  }

  .entry-icon {
    display: grid;
    flex: none;
    place-items: center;
    color: var(--drive-muted, #596b5f);
  }

  .entry-icon.folder-icon { color: var(--drive-accent, #3b6e52); }
  .entry-icon.image-icon { color: var(--drive-image, #4e678a); }

  .entry-title-line { display: flex; align-items: center; gap: 0.3rem; min-width: 0; }
  .entry-hidden { display: inline-flex; flex: none; color: var(--drive-vault-accent); }

  .entry-title {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    min-width: 0;
  }

  .modified, .size { white-space: nowrap; }
  .entry-item .modified, .entry-item .size {
    color: var(--drive-muted, #5a6860);
    font-size: 0.77rem;
    font-variant-numeric: tabular-nums;
  }

  .grid-view {
    display: grid;
    grid-template-columns: repeat(var(--entry-columns), minmax(0, 1fr));
    grid-auto-rows: var(--entry-height);
    padding-inline: 0.2rem;
  }

  .grid-view .entry-item {
    position: relative;
    margin: 0.25rem;
    border-color: var(--drive-border, #dfe7de);
    border-radius: 0.62rem;
    background: var(--drive-surface, #fff);
  }

  .grid-view .entry-item:hover { background: var(--drive-hover, #f1f5ef); }
  .grid-view .entry-item.marked, .grid-view .entry-item.drop-target {
    border-color: var(--drive-accent, #3b6e52);
    background: var(--drive-selected, #e8f2eb);
  }

  .grid-view .entry-name {
    position: relative;
    display: block;
    width: 100%;
    height: 100%;
    overflow: hidden;
    padding: 0;
    border: 0;
    border-radius: inherit;
  }

  .grid-view .entry-name:focus-visible { outline-offset: -3px; }

  .grid-view .entry-icon {
    box-sizing: border-box;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: var(--drive-tile, #edf2ec);
  }

  .grid-view .entry-item:not(.media-tile) .entry-icon { padding-bottom: 1.65rem; }
  .grid-view .entry-item:not(.media-tile):hover .entry-icon { background: var(--drive-control-hover, #dce9df); }

  .grid-view .entry-icon img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
  .grid-view .pdf-thumbnail img { object-fit: contain; }

  .grid-view .entry-title-line {
    position: absolute;
    inset: auto 0 0;
    padding: 1.3rem 0.65rem 0.6rem;
    line-height: 1.2;
  }
  .grid-view :is(.media-tile, .entry-item:has(:global(.video-hover-preview.playing))) .entry-title-line {
    background: linear-gradient(transparent, rgb(9 15 18 / 88%));
    color: #fff;
  }
  .grid-view .media-tile .entry-hidden { color: #f5d4fb; }
  .grid-view .entry-item:is(.marked, .drop-target) .entry-name::after {
    position: absolute;
    inset: 0;
    content: '';
    border-radius: inherit;
    box-shadow: inset 0 0 0 2px var(--drive-accent);
    pointer-events: none;
  }

  .entry-selection {
    display: grid;
    flex: none;
    place-items: center;
    width: 1.2rem;
    height: 1.2rem;
    margin-inline-start: auto;
    border: 1px solid var(--drive-muted);
    border-radius: 50%;
    background: var(--drive-surface);
  }
  .marked .entry-selection { border-color: var(--drive-accent); background: var(--drive-selected); color: var(--drive-accent); }
  :is(.grid-view, .photo-view) .entry-selection { position: absolute; z-index: 1; inset: 0.35rem 0.35rem auto auto; }

  .grid-view .modified, .grid-view .size { display: none; }
  .grouped-view { bottom: 0; overflow: clip; }
  .grouped-view .entry-item { position: absolute; }
  .with-photo-scrollbar .entry-viewport { overflow-anchor: none; }
  .photo-day {
    position: absolute;
    inset-inline: 0;
    display: flex;
    align-items: center;
    color: var(--drive-text);
    font-weight: 650;
  }
  .photo-day label {
    display: inline-flex;
    align-items: center;
    gap: 0.45rem;
    min-height: 100%;
    padding-inline: 0.4rem;
    cursor: pointer;
  }
  .photo-day label:has(input:disabled) { cursor: default; }
  .photo-day input { width: 1.05rem; height: 1.05rem; margin: 0; accent-color: var(--drive-accent); }
  .photo-view .entry-item { border: 0; }
  .photo-view .entry-name, .photo-view .entry-icon, .photo-view img {
    display: grid;
    place-items: center;
    width: 100%;
    height: 100%;
  }
  .photo-view .entry-name {
    position: relative;
    grid-template: minmax(0, 1fr) / minmax(0, 1fr);
    overflow: hidden;
    border: 0;
    border-radius: 0;
  }
  .photo-view .entry-item.marked .entry-name::after {
    position: absolute;
    inset: 0;
    content: '';
    box-shadow: inset 0 0 0 3px var(--drive-accent);
    pointer-events: none;
  }
  .photo-view .entry-name:focus-visible { z-index: 1; outline-offset: -3px; }
  .photo-view .entry-item:hover:not(.marked):has(.waiting-for-thumbnail) { background: transparent; }
  .entry-window .entry-icon.waiting-for-thumbnail { background: transparent; }
  .photo-view img { object-fit: contain; }
  .photo-view .modified, .photo-view .size { display: none; }
  .photo-hidden { position: absolute; top: 0.3rem; left: 0.3rem; background: var(--drive-surface); padding: 0.15rem; }
  .entry-play {
    position: absolute;
    inset: 50% auto auto 50%;
    display: grid;
    width: 2rem;
    aspect-ratio: 1;
    place-items: center;
    border-radius: 50%;
    background: rgb(5 9 13 / 72%);
    color: #fff;
    transform: translate(-50%, -50%);
    pointer-events: none;
  }
  .entry-play::after {
    content: '';
    width: .65rem;
    height: .85rem;
    margin-left: .12rem;
    background: currentColor;
    clip-path: polygon(0 0, 100% 50%, 0 100%);
  }
  .entry-name:has(:global(.video-hover-preview.playing)) .entry-play { visibility: hidden; }

  .entry-pagination {
    display: flex;
    justify-content: center;
    padding: 0.45rem;
    border-top: 1px solid var(--drive-border, #dfe7de);
  }

  .entry-pagination button {
    min-height: 1.95rem;
    padding: 0.2rem 0.85rem;
    border-color: var(--drive-border, #dfe7de);
    background: var(--drive-surface, #fff);
  }

  .entry-pagination button:hover:enabled { background: var(--drive-hover, #f1f5ef); }
  .entry-pagination button:disabled { cursor: default; opacity: 0.6; }

  @container (max-width: 38rem) {
    .entry-header, .list-view .entry-item {
      grid-template-columns: minmax(0, 1fr) 5rem 2.25rem;
    }
    .modified { display: none; }
  }

  @container (max-width: 24rem) {
    .entry-header, .list-view .entry-item {
      grid-template-columns: minmax(0, 1fr) 2.25rem;
      gap: 0.4rem;
    }
    .size { display: none; }
  }
</style>
