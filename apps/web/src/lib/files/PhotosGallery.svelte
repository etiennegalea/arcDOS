<script module lang="ts">
  import type { Snippet } from 'svelte';

  export type PhotoVisibility = 'all' | 'open' | 'vaulted';

  export type PhotoGalleryView = {
    controls: Snippet;
    gallery: Snippet<[Snippet]>;
    preview: Snippet;
    footer: Snippet<[number]>;
    key: string;
    pending: boolean;
    canSelectDays: boolean;
  };
</script>

<script lang="ts">
  import { onDestroy, untrack } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { PhotoFace, VectorFile } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import { searchableFileTypes } from './file-types';
  import Icon from './Icon.svelte';
  import MobileOptions from './MobileOptions.svelte';
  import { photoDate, type PhotoEntry } from './photo-layout';
  import Preview from './Preview.svelte';
  import PhotoFaces from './PhotoFaces.svelte';
  import type { GifPlayback } from './thumbnail-frame';

  type Photo = VectorFile & PhotoEntry;
  let { client, items = $bindable<PhotoEntry[]>([]), busy = $bindable(false), previewEntry, vaultUnlocked, gifPlayback, visibility = $bindable<PhotoVisibility>('all'), previous, next, onClose, onDownload, onOpenFolder, children }: {
    client: FileClient;
    items?: PhotoEntry[];
    busy?: boolean;
    previewEntry: Entry | null;
    vaultUnlocked: boolean;
    gifPlayback: GifPlayback;
    visibility?: PhotoVisibility;
    previous?: () => void;
    next?: () => void;
    onClose: () => void;
    onDownload: (entry: Entry) => void;
    onOpenFolder: () => void;
    children: Snippet<[PhotoGalleryView]>;
  } = $props();

  const imageExtensions = searchableFileTypes.find((type) => type.id === 'images')!.extensions;
  const videoExtensions = searchableFileTypes.find((type) => type.id === 'video')!.extensions;
  const extensions = [...imageExtensions, ...videoExtensions];
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  const noSelection = new Set<string>();

  let field: HTMLInputElement;
  let photos = $state.raw<Photo[]>([]);
  let pending = $state(true);
  let loadError = $state('');
  let refreshCount = $state(0);
  let query = $state('');
  let category = $state('');
  let person = $state('');
  let faceGroup = $state('');
  let format = $state('');
  let mediaType = $state('');
  let includeVisual = $state(true);
  let searchError = $state(false);
  let searching = $state(false);
  let previewBusy = $state(false);
  let visualIds = $state.raw<ReadonlySet<string>>(noSelection);
  let activeFaceId = $state('');
  let editingPeople = $state(false);
  let peopleValue = $state('');
  let peopleError = $state('');
  let peopleRequest = $state.raw<AbortController>();
  let metadataRequest: AbortController | undefined;
  let refreshAfterLoad = false;

  const photosById = $derived(new Map(photos.map((photo) => [photo.entry.entryId, photo])));
  const active = $derived(previewEntry ? photosById.get(previewEntry.entryId) : undefined);
  $effect(() => { busy = pending || searching || (active !== undefined && previewBusy); });
  const activeImage = $derived(active && imageExtensions.includes(extension(active.entry.name)) ? active : undefined);
  const terms = $derived(fold(query).match(/[\p{L}\p{N}]+/gu) ?? []);
  const categories = $derived(unique(photos.map((photo) => photo.imageTopic)));
  const people = $derived(unique(photos.flatMap(photoNames)));
  const faceGroups = $derived(summarizeFaces(photos));
  const formats = $derived(unique(photos.map((photo) => extension(photo.entry.name))));
  const filtered = $derived.by(() => {
    return photos.filter((photo) => {
      if (visibility === 'open' && photo.entry.hidden) return false;
      if (visibility === 'vaulted' && (!vaultUnlocked || !photo.entry.hidden)) return false;
      if (category === 'unclassified' ? photo.imageTopic : category && category !== `topic:${fold(photo.imageTopic)}`) return false;
      const visibleFaces = photo.faces.filter((face) => !face.hidden);
      if (faceGroup === 'any' ? !visibleFaces.length : faceGroup && !visibleFaces.some((face) => face.groupId === faceGroup)) return false;
      const names = photoNames(photo);
      if (person && !names.some((name) => fold(name) === person)) return false;
      const suffix = extension(photo.entry.name);
      if (format && suffix !== format) return false;
      if (mediaType && (mediaType === 'images' ? !imageExtensions.includes(suffix) : !videoExtensions.includes(suffix))) return false;
      if (!terms.length || visualIds.has(photo.entry.entryId)) return true;
      const metadata = fold([photo.path, photo.imageTopic, ...photo.tags, ...names].join(' '));
      return terms.every((term) => metadata.includes(term));
    }).map(({ entry, date }) => ({ entry, date }));
  });
  const mediaCount = $derived(filtered.some(({ entry }) => videoExtensions.includes(extension(entry.name))) ? 'media item' : 'photo');
  const resetKey = $derived(JSON.stringify([query, category, person, faceGroup, format, mediaType, visibility, includeVisual, refreshCount]));

  $effect(() => { items = filtered; });
  $effect(() => { void previewEntry?.entryId; untrack(resetPreview); });

  function fold(value: string) {
    return value.normalize('NFD').replace(/\p{M}/gu, '').toLowerCase();
  }

  function extension(filename: string) {
    const dot = filename.lastIndexOf('.');
    return dot > 0 ? filename.slice(dot + 1).toLowerCase() : '';
  }

  function unique(values: string[]) {
    const distinct = new Map(values.filter(Boolean).map((value) => [fold(value), value]));
    return [...distinct.values()].sort(collator.compare);
  }

  function photoNames(photo: Photo) {
    return [...photo.photoPeople, ...photo.faces.flatMap((face) => !face.hidden && face.groupName ? [face.groupName] : [])];
  }

  function summarizeFaces(items: Photo[]) {
    const groups = new SvelteMap<string, { name: string; photos: number }>();
    for (const photo of items) {
      const alreadyCounted = new SvelteSet<string>();
      for (const face of photo.faces) {
        if (face.hidden || alreadyCounted.has(face.groupId)) continue;
        alreadyCounted.add(face.groupId);
        const group = groups.get(face.groupId);
        groups.set(face.groupId, { name: face.groupName, photos: (group?.photos ?? 0) + 1 });
      }
    }
    return [...groups].sort(([first], [second]) => first.localeCompare(second))
      .map(([id, group], index) => ({ id, label: group.name || `Person ${index + 1}`, photos: group.photos, named: !!group.name }))
      .sort((a, b) => Number(b.named) - Number(a.named) || collator.compare(a.label, b.label));
  }

  export function refresh() { refreshCount += 1; }
  export function focusSearch() { field?.focus(); }

  $effect(() => {
    void refreshCount;
    const source = client;
    const request = new AbortController();
    void loadPhotos(source, request.signal);
    return () => request.abort();
  });

  $effect(() => {
    const source = client;
    const text = query.trim();
    const enabled = includeVisual;
    visualIds = noSelection;
    searching = false;
    searchError = false;
    if (!enabled || !text || !terms.length) return;
    const request = new AbortController();
    searching = true;
    const timer = setTimeout(async () => {
      try {
        const { hits } = await source.search.searchFiles({
          query: text,
          filters: { kind: EntryKind.FILE, extensions },
          limit: 100,
          semanticEnabled: true
        }, rpcOptions(request.signal));
        if (!request.signal.aborted) {
          visualIds = new Set(hits.flatMap((hit) => hit.entry ? [hit.entry.entryId] : []));
        }
      } catch {
        if (!request.signal.aborted) searchError = true;
      } finally {
        if (!request.signal.aborted) searching = false;
      }
    }, 250);
    return () => {
      clearTimeout(timer);
      request.abort();
    };
  });

  async function loadPhotos(source: FileClient, signal: AbortSignal) {
    metadataRequest?.abort();
    pending = true;
    loadError = '';
    photos = [];
    const collected = new SvelteMap<string, Photo>();
    let lastPaint = -Infinity;
    try {
      await readPhotoPages(source, signal, (batch) => {
        for (const photo of batch) collected.set(photo.entry.entryId, photo);
        if (collected.size && performance.now() - lastPaint >= 300) {
          lastPaint = performance.now();
          photos = [...collected.values()];
        }
      });
      if (!signal.aborted) photos = [...collected.values()];
    } catch (error) {
      if (!signal.aborted) {
        photos = [...collected.values()];
        loadError = fileError(error);
      }
    } finally {
      if (!signal.aborted) {
        pending = false;
        if (refreshAfterLoad) {
          refreshAfterLoad = false;
          refreshMetadata();
        }
      }
    }
  }

  async function readPhotoPages(source: FileClient, signal: AbortSignal, receive: (batch: Photo[]) => void) {
    let token = '';
    do {
      const page = await source.search.listVectorFiles({
        pageToken: token, photosOnly: true, includeVideos: true
      }, rpcOptions(signal));
      if (signal.aborted) return;
      const batch = page.files.flatMap((photo) => {
        const entry = photo.entry;
        return entry?.kind === EntryKind.FILE && !entry.trashed && extensions.includes(extension(entry.name))
          ? [{ ...photo, entry, date: photoDate(entry, photo.captureDate) }] : [];
      });
      receive(batch);
      if (page.nextPageToken && page.nextPageToken <= token) throw new Error('Photo listing could not continue.');
      token = page.nextPageToken;
    } while (token);
  }

  export function refreshMetadata() {
    if (pending) {
      refreshAfterLoad = true;
      return;
    }
    if (!photos.length) return;
    metadataRequest?.abort();
    const request = new AbortController();
    metadataRequest = request;
    const updates = new SvelteMap<string, { revision: string; captureDate: string; date: Date | null }>();
    void readPhotoPages(client, request.signal, (batch) => {
      for (const { entry, captureDate, date } of batch) updates.set(entry.entryId, { revision: entry.revision, captureDate, date });
    }).then(() => {
      if (request.signal.aborted) return;
      let changed = false;
      const refreshed = photos.map((photo) => {
        const update = updates.get(photo.entry.entryId);
        if (!update || update.revision !== photo.entry.revision || update.captureDate === photo.captureDate) return photo;
        changed = true;
        return { ...photo, captureDate: update.captureDate, date: update.date };
      });
      if (changed) photos = refreshed;
    }).catch(() => {
      // Keep using the loaded gallery if background metadata refresh fails.
    }).finally(() => {
      if (metadataRequest === request) metadataRequest = undefined;
    });
  }

  function resetPreview() {
    peopleRequest?.abort();
    peopleRequest = undefined;
    activeFaceId = '';
    editingPeople = false;
    peopleError = '';
  }

  function editPeople(photo: Photo) {
    peopleValue = photo.photoPeople.join('\n');
    peopleError = '';
    editingPeople = true;
  }

  async function savePeople(event: SubmitEvent, entry: Entry) {
    event.preventDefault();
    if (peopleRequest) return;
    const request = new AbortController();
    peopleRequest = request;
    peopleError = '';
    try {
      const { people } = await client.search.setPhotoPeople({
        entryId: entry.entryId,
        expectedRevision: entry.revision,
        people: peopleValue.split('\n').map((name) => name.trim()).filter(Boolean)
      }, rpcOptions(request.signal));
      if (request.signal.aborted) return;
      photos = photos.map((photo) => photo.entry.entryId === entry.entryId ? { ...photo, photoPeople: people } : photo);
      if (person && !photos.some((photo) => photoNames(photo).some((name) => fold(name) === person))) person = '';
      editingPeople = false;
    } catch (error) {
      if (!request.signal.aborted) peopleError = fileError(error);
    } finally {
      if (peopleRequest === request) peopleRequest = undefined;
    }
  }

  function updateFace(updated: PhotoFace, renamed: boolean) {
    photos = photos.map((photo) => {
      if (!photo.faces.some((face) => face.faceId === updated.faceId || (renamed && face.groupId === updated.groupId))) return photo;
      const faces = photo.faces.map((face) => face.faceId === updated.faceId ? updated
        : renamed && face.groupId === updated.groupId ? { ...face, groupName: updated.groupName } : face);
      return { ...photo, faces };
    });
  }

  onDestroy(() => {
    peopleRequest?.abort();
    metadataRequest?.abort();
  });
</script>

{#snippet controls()}
    <label class="photo-search">
      <Icon name="search" size={17} />
      <input type="search" bind:this={field} bind:value={query} maxlength="256" aria-label="Search photos" placeholder="Search" />
    </label>
    <button class="drive-semantic-toggle photo-match" type="button" aria-label="Match image content" title="Match image content"
      aria-pressed={includeVisual} onclick={() => { includeVisual = !includeVisual; }}><Icon name="sparkles" size={18} /></button>
  <MobileOptions label="Photo filters" always active={Boolean(category || person || faceGroup || format || mediaType)}>
  <div class="controls">
    <label class="filter">
      Category
      <select bind:value={category}>
        <option value="">All categories</option>
        <option value="unclassified">Unclassified</option>
        {#each categories as topic (fold(topic))}<option value={`topic:${fold(topic)}`}>{topic}</option>{/each}
      </select>
    </label>
    <label class="filter">
      People and pets
      <select bind:value={person}>
        <option value="">Everyone</option>
        {#each people as name (fold(name))}<option value={fold(name)}>{name}</option>{/each}
      </select>
    </label>
    {#if faceGroups.length}
      <label class="filter">
        Face group
        <select bind:value={faceGroup}>
          <option value="">All photos</option>
          <option value="any">Any detected face</option>
          {#each faceGroups.filter((group) => group.named || group.photos > 1 || group.id === faceGroup) as group (group.id)}
            <option value={group.id}>{group.label} ({group.photos})</option>
          {/each}
        </select>
      </label>
    {/if}
    <label class="filter">
      Format
      <select bind:value={format}>
        <option value="">All formats</option>
        {#each formats as item (item)}<option value={item}>{item.toUpperCase()}</option>{/each}
      </select>
    </label>
    <label class="filter">
      Visibility
      <select bind:value={visibility}>
        <option value="all">All</option>
        <option value="open">Open</option>
        <option value="vaulted">Vaulted</option>
      </select>
    </label>
    {#if visibility === 'vaulted' && !vaultUnlocked}<p class="gallery-error" role="status">Unlock the vault to view vaulted media.</p>{/if}
    <label class="filter">
      Media type
      <select bind:value={mediaType}>
        <option value="">All media</option>
        <option value="images">Pictures</option>
        <option value="videos">Videos</option>
      </select>
    </label>
  </div>
  </MobileOptions>
{/snippet}

{#snippet footer(selected: number)}
  <div class="drive-footer-details photo-footer">
    {#if searchError}<span role="status">Content search is unavailable. Showing metadata matches.</span>{/if}
    <span role="status">{pending ? 'Discovering photos…' : searching ? 'Searching photos…' : `${filtered.length.toLocaleString()} ${mediaCount}${filtered.length === 1 ? '' : 's'}${selected ? ` (${selected} selected)` : ''}`}</span>
  </div>
{/snippet}

{#snippet gallery(canvas: Snippet)}
<section class="gallery" aria-label="Photo gallery" aria-busy={pending}>
  {#if loadError}
    <p class="gallery-error" role="alert">{loadError} <button type="button" onclick={refresh}>Try again</button></p>
  {/if}
  {#if !filtered.length && !pending && !searching && !loadError}
    <p class="drive-placeholder">{photos.length ? 'No photos match these filters.' : 'No photos have been discovered in this workspace.'}</p>
  {/if}
  {@render canvas()}
</section>
{/snippet}

{#snippet mediaPreview()}
{#if active}
  <Preview entry={active.entry} load={client.content} bind:busy={previewBusy} photoFullscreen {gifPlayback} {previous} {next} {onClose} {onDownload} {onOpenFolder}>
    {#snippet imageOverlay()}
      {#each active.faces as face, index (face.faceId)}
        {#if !face.hidden}
          <button type="button" class="face-box" class:current={activeFaceId ? activeFaceId === face.faceId : index === 0}
            style:left={`${face.left * 100}%`} style:top={`${face.top * 100}%`}
            style:width={`${(face.right - face.left) * 100}%`}
            style:height={`${(face.bottom - face.top) * 100}%`}
            aria-label={`Select face ${index + 1}`} onclick={() => { activeFaceId = face.faceId; }}>
            <span>{index + 1}</span>
          </button>
        {/if}
      {/each}
    {/snippet}
    {#snippet extraDetails()}
      <section class="photo-details" aria-label="Photo classification">
        <p title={active.path}>{active.path}</p>
        <div class="photo-actions"><button type="button" onclick={onOpenFolder}>Open containing folder</button></div>
        {#if activeImage?.imageTopic}<p>Category · {activeImage.imageTopic}{activeImage.imageTopicManual ? ' · Manual' : ' · Suggested'}</p>{/if}
        {#if activeImage && editingPeople}
          <form onsubmit={(event) => savePeople(event, active!.entry)}>
            <label>
              People and pets
              <textarea rows="3" bind:value={peopleValue} disabled={!!peopleRequest}
                placeholder="One name per line"></textarea>
            </label>
            {#if peopleError}<p role="alert">{peopleError}</p>{/if}
            <div class="photo-actions">
              <button type="submit" disabled={!!peopleRequest}>Save names</button>
              <button type="button" disabled={!!peopleRequest} onclick={() => { editingPeople = false; }}>Cancel</button>
            </div>
          </form>
        {:else if activeImage}
          <div class="photo-actions">
            {#if active.photoPeople.length}<p>{active.photoPeople.join(', ')}</p>{/if}
            <button type="button" onclick={() => editPeople(active!)}>Edit people and pets</button>
          </div>
        {/if}
        {#if active.faces.length}
          <PhotoFaces {client} entry={active.entry} faces={active.faces} groups={faceGroups}
            bind:activeId={activeFaceId} onChange={updateFace} />
        {/if}
      </section>
    {/snippet}
  </Preview>
{/if}
{/snippet}

{@render children({ controls, gallery, preview: mediaPreview, footer, key: resetKey, pending, canSelectDays: !pending && !loadError })}

<style>
  .gallery { display: flex; flex: 1; min-height: 0; flex-direction: column; }
  .controls { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: .65rem; align-items: end; }
  .photo-search {
    box-sizing: border-box;
    display: flex;
    min-width: 0;
    min-height: 2.5rem;
    flex: 1;
    align-items: center;
    gap: .4rem;
    border: 1px solid var(--drive-border);
    border-radius: .48rem;
    padding: 0 .55rem;
    background: var(--drive-bg);
    color: var(--drive-muted);
  }
  .photo-search :global(svg) { flex: none; }
  .photo-search input { width: 100%; min-width: 0; padding: .4rem 0; background: transparent; border: none; }
  .photo-search:focus-within { outline: 2px solid var(--drive-accent); outline-offset: 1px; }
  .photo-search input:focus { outline: none; }
  .filter { display: grid; min-width: 0; gap: .2rem; color: var(--drive-muted); font-size: .75rem; }
  input, select, textarea, button { color: var(--drive-text); font: inherit; }
  select, textarea, .photo-actions button, .gallery-error button { background: var(--drive-surface); border: 1px solid var(--drive-border); border-radius: .4rem; padding: .42rem .5rem; }
  select { width: 100%; }
  .photo-match { width: 2.5rem; height: 2.5rem; border-radius: .48rem; }
  .photo-footer { display: grid; text-align: right; gap: .15rem; }
  .gallery-error { color: var(--drive-text); font-size: .85rem; }
  .photo-details { display: grid; gap: .35rem; padding: .45rem 1rem; color: var(--drive-muted); font-size: .83rem; }
  .photo-details p { margin: 0; overflow-wrap: anywhere; }
  .photo-details label { display: grid; gap: .25rem; }
  .photo-details textarea { width: 100%; box-sizing: border-box; resize: vertical; }
  .photo-actions { display: flex; flex-wrap: wrap; align-items: center; gap: .35rem; margin-top: .3rem; }
  .face-box { position: absolute; min-height: 0; padding: 0; border: 2px solid #fff; outline: 1px solid #16262e;
    background: transparent; color: #fff; pointer-events: auto; cursor: pointer; }
  .face-box.current, .face-box:focus-visible { border-color: #f5cd69; }
  .face-box span { position: absolute; top: 0; left: 0; background: #16262e; padding: .08rem .3rem; font-size: .75rem; }
  @media (max-width: 360px) {
    .photo-search :global(svg) { display: none; }
  }
</style>
