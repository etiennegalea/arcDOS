<script lang="ts">
  import { onDestroy } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { PhotoFace, VectorFile } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import Entries from './Entries.svelte';
  import { searchableFileTypes } from './file-types';
  import Icon from './Icon.svelte';
  import Preview from './Preview.svelte';
  import PhotoFaces from './PhotoFaces.svelte';

  type Photo = VectorFile & { entry: Entry };
  let { client, loadThumbnail, onDownload }: {
    client: FileClient;
    loadThumbnail?: (entry: Entry, signal: AbortSignal) => Promise<Blob | null>;
    onDownload: (entry: Entry) => void;
  } = $props();

  const extensions = searchableFileTypes.find((type) => type.id === 'images')!.extensions;
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  const noSelection = new Set<string>();
  const noAction = () => {};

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
  let sort = $state<'newest' | 'name'>('newest');
  let includeVisual = $state(true);
  let searchError = $state(false);
  let searching = $state(false);
  let visualIds = $state.raw<ReadonlySet<string>>(noSelection);
  let activeId = $state('');
  let activeFaceId = $state('');
  let editingPeople = $state(false);
  let peopleValue = $state('');
  let peopleError = $state('');
  let peopleRequest = $state.raw<AbortController>();

  const photosById = $derived(new Map(photos.map((photo) => [photo.entry.entryId, photo])));
  const active = $derived(photosById.get(activeId));
  const terms = $derived(fold(query).match(/[\p{L}\p{N}]+/gu) ?? []);
  const categories = $derived(unique(photos.map((photo) => photo.imageTopic)));
  const people = $derived(unique(photos.flatMap(photoNames)));
  const faceGroups = $derived(summarizeFaces(photos));
  const formats = $derived(unique(photos.map((photo) => extension(photo.entry.name))));
  const filtered = $derived.by(() => {
    return photos.filter((photo) => {
      if (category === 'unclassified' ? photo.imageTopic : category && category !== `topic:${fold(photo.imageTopic)}`) return false;
      const visibleFaces = photo.faces.filter((face) => !face.hidden);
      if (faceGroup === 'any' ? !visibleFaces.length : faceGroup && !visibleFaces.some((face) => face.groupId === faceGroup)) return false;
      const names = photoNames(photo);
      if (person && !names.some((name) => fold(name) === person)) return false;
      if (format && extension(photo.entry.name) !== format) return false;
      if (!terms.length || visualIds.has(photo.entry.entryId)) return true;
      const metadata = fold([photo.path, photo.imageTopic, ...photo.tags, ...names].join(' '));
      return terms.every((term) => metadata.includes(term));
    }).sort((left, right) => {
      if (sort === 'newest') {
        const a = left.entry.modifiedAt?.seconds ?? 0n;
        const b = right.entry.modifiedAt?.seconds ?? 0n;
        if (a !== b) return a > b ? -1 : 1;
        const nanos = (right.entry.modifiedAt?.nanos ?? 0) - (left.entry.modifiedAt?.nanos ?? 0);
        if (nanos) return nanos;
      }
      return collator.compare(left.entry.name, right.entry.name) || collator.compare(left.path, right.path);
    }).map((photo) => photo.entry);
  });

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
    pending = true;
    loadError = '';
    photos = [];
    const collected = new SvelteMap<string, Photo>();
    let token = '';
    try {
      do {
        const page = await source.search.listVectorFiles({ pageToken: token, photosOnly: true }, rpcOptions(signal));
        if (signal.aborted) return;
        for (const photo of page.files) {
          const entry = photo.entry;
          if (entry?.kind === EntryKind.FILE && !entry.trashed && extensions.includes(extension(entry.name))) {
            collected.set(entry.entryId, { ...photo, entry });
          }
        }
        if (!photos.length && collected.size) photos = [...collected.values()];
        if (page.nextPageToken && page.nextPageToken <= token) throw new Error('Photo listing could not continue.');
        token = page.nextPageToken;
      } while (token);
      photos = [...collected.values()];
    } catch (error) {
      if (!signal.aborted) {
        photos = [...collected.values()];
        loadError = fileError(error);
      }
    } finally {
      if (!signal.aborted) pending = false;
    }
  }

  function openPhoto(entry: Entry) {
    if (activeId === entry.entryId) return;
    closePhoto();
    activeId = entry.entryId;
  }

  function closePhoto() {
    peopleRequest?.abort();
    peopleRequest = undefined;
    activeId = '';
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

  onDestroy(() => peopleRequest?.abort());
</script>

<section class="gallery" aria-label="Photo gallery">
  <div class="controls">
    <label class="photo-search">
      <Icon name="search" size={17} />
      <input type="search" bind:this={field} bind:value={query} maxlength="256" aria-label="Search photos" placeholder="Search photos" />
    </label>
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
      Sort
      <select bind:value={sort}>
        <option value="newest">Recently modified</option>
        <option value="name">Name A–Z</option>
      </select>
    </label>
    <button class="drive-icon-button" type="button" aria-label="Refresh photos" title="Refresh photos" onclick={refresh}>
      <Icon name="refresh" size={17} />
    </button>
  </div>
  <div class="gallery-status">
    <span role="status">{pending ? 'Discovering photos…' : searching ? 'Searching photos…' : `${filtered.length.toLocaleString()} ${filtered.length === 1 ? 'photo' : 'photos'}`}</span>
    <label><input type="checkbox" bind:checked={includeVisual} /> Match image content</label>
    {#if searchError}<span role="status">Content search is unavailable. Showing metadata matches.</span>{/if}
  </div>
  {#if loadError}
    <p class="gallery-error" role="alert">{loadError} <button type="button" onclick={refresh}>Try again</button></p>
  {/if}
  {#if filtered.length}
    <div class="grid">
      <Entries entries={filtered} view="grid" listLabel="Photos" selected={noSelection} favorites={noSelection} readOnly
        resetKey={JSON.stringify([query, category, person, faceGroup, format, sort, refreshCount])}
        hasMore={false} loadingMore={false} onLoadMore={noAction}
        onOpen={openPhoto} onInspect={openPhoto} onSelect={openPhoto}
        onMoveDrop={noAction} onUploadDrop={noAction} {loadThumbnail} />
    </div>
  {:else if !pending && !searching && !loadError}
    <p class="drive-placeholder">{photos.length ? 'No photos match these filters.' : 'No photos have been discovered in this workspace.'}</p>
  {/if}
</section>

{#if active}
  <Preview entry={active.entry} load={client.content} modal onClose={closePhoto} {onDownload} onOpenFolder={noAction}>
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
        {#if active.imageTopic}<p>Category · {active.imageTopic}{active.imageTopicManual ? ' · Manual' : ' · Suggested'}</p>{/if}
        {#if editingPeople}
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
        {:else}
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

<style>
  .gallery { display: flex; flex: 1; min-height: 0; flex-direction: column; }
  .controls { display: flex; flex-wrap: wrap; align-items: end; gap: .55rem; margin-bottom: .65rem; }
  .photo-search { display: flex; min-width: min(12rem, 100%); flex: 1 1 12rem; align-items: center; gap: .4rem; border: 1px solid var(--drive-border); border-radius: .45rem; padding: 0 .55rem; }
  .photo-search input { width: 100%; padding: .5rem 0; background: transparent; border: none; }
  .photo-search:focus-within { outline: 1px solid var(--drive-accent); }
  .photo-search input:focus { outline: none; }
  .filter { display: grid; min-width: 0; gap: .2rem; color: var(--drive-muted); font-size: .75rem; }
  input, select, textarea, button { color: var(--drive-text); font: inherit; }
  select, textarea, .photo-actions button, .gallery-error button { background: var(--drive-surface); border: 1px solid var(--drive-border); border-radius: .4rem; padding: .42rem .5rem; }
  select { max-width: min(100%, 12rem); }
  .gallery-status { display: flex; flex-wrap: wrap; align-items: center; gap: .35rem .9rem; color: var(--drive-muted); font-size: .8rem; }
  .gallery-status label { display: flex; align-items: center; gap: .15rem; }
  .grid { display: flex; flex: 1; min-height: 0; flex-direction: column; margin-top: .5rem; }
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
</style>
