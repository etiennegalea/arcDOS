<script module lang="ts">
  import type { Snippet } from 'svelte';

  export type PhotoVisibility = 'all' | 'open' | 'vaulted';
  export type PhotoSection = 'people' | 'pets';

  export type PhotoGalleryView = {
    controls: Snippet;
    gallery: Snippet<[Snippet]>;
    preview: Snippet;
    footer: Snippet<[number]>;
    key: string;
    canSelectDays: boolean;
  };
</script>

<script lang="ts">
  import type { MessageInitShape } from '@bufbuild/protobuf';
  import { onDestroy, untrack } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { PhotoFace, UpdatePhotoFaceRequestSchema, VectorFile } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import ContextMenu, { type MenuAnchor } from './ContextMenu.svelte';
  import { searchableFileTypes } from './file-types';
  import Icon from './Icon.svelte';
  import LoadingSpinner from './LoadingSpinner.svelte';
  import MobileOptions from './MobileOptions.svelte';
  import { photoDate, type PhotoEntry } from './photo-layout';
  import PhotoSubjectCover from './PhotoSubjectCover.svelte';
  import Preview from './Preview.svelte';
  import type { GifPlayback } from './thumbnail-frame';
  import './face-tile.css';

  type Photo = VectorFile & PhotoEntry;
  let { client, subjectSection, onSubjectChange, items = $bindable<PhotoEntry[]>([]), busy = $bindable(false), previewEntry,
    infoOnly, infoModal, vaultUnlocked, gifPlayback, visibility = $bindable<PhotoVisibility>('all'), previous, next,
    onClose, onDownload, onOpenFolder, onOpenFile, children }: {
    client: FileClient;
    subjectSection?: PhotoSection;
    onSubjectChange: () => void;
    items?: PhotoEntry[];
    busy?: boolean;
    previewEntry: Entry | null;
    infoOnly: boolean;
    infoModal: boolean;
    vaultUnlocked: boolean;
    gifPlayback: GifPlayback;
    visibility?: PhotoVisibility;
    previous?: () => void;
    next?: () => void;
    onClose: () => void;
    onDownload: (entry: Entry) => void;
    onOpenFolder: () => void;
    onOpenFile: (entry: Entry) => void;
    children: Snippet<[PhotoGalleryView]>;
  } = $props();

  const imageExtensions = searchableFileTypes.find((type) => type.id === 'images')!.extensions;
  const videoExtensions = searchableFileTypes.find((type) => type.id === 'video')!.extensions;
  const extensions = [...imageExtensions, ...videoExtensions];
  const collator = new Intl.Collator(undefined, { numeric: true, sensitivity: 'base' });
  const noSelection = new Set<string>();

  let field = $state<HTMLInputElement>();
  let photos = $state.raw<Photo[]>([]);
  let pending = $state(true);
  let loadError = $state('');
  let refreshCount = $state(0);
  let query = $state('');
  let category = $state('');
  let person = $state('');
  let faceGroup = $state('');
  let format = $state('');
  let subjectId = $state('');
  let subjectLimit = $state(1);
  let mediaType = $state('');
  let includeVisual = $state(true);
  let searchError = $state(false);
  let searching = $state(false);
  let previewBusy = $state(false);
  let visualIds = $state.raw<ReadonlySet<string>>(noSelection);
  let editingPeople = $state(false);
  let peopleValue = $state('');
  let peopleError = $state('');
  let peopleRequest = $state.raw<AbortController>();
  const selectedGroups = new SvelteSet<string>();
  let groupAnchor = '';
  let selectingGroups = $state(false);
  let groupMenu = $state.raw<MenuAnchor & { group: EditableSubjectGroup; selection: EditableSubjectGroup[] }>();
  let groupEdit = $state.raw<{ group: EditableSubjectGroup; action: GroupAction; selection: EditableSubjectGroup[] }>();
  let groupDialog = $state<HTMLDialogElement>();
  let groupName = $state('');
  let groupTarget = $state('');
  let groupError = $state('');
  let groupRequest = $state.raw<AbortController>();
  const groupDialogTitle = $props.id();
  let metadataRequest: AbortController | undefined;
  let refreshAfterLoad = false;

  const photosById = $derived(new Map(photos.map((photo) => [photo.entry.entryId, photo])));
  const active = $derived(previewEntry ? photosById.get(previewEntry.entryId) : undefined);
  $effect(() => { busy = pending || searching || (!!previewEntry && previewBusy); });
  const activeImage = $derived(active && imageExtensions.includes(extension(active.entry.name)) ? active : undefined);
  const terms = $derived(fold(query).match(/[\p{L}\p{N}]+/gu) ?? []);
  const galleryPhotos = $derived(subjectSection
    ? photos.filter(({ entry }) => !entry.faceMatchingDisabled && !entry.faceMatchingDisabledByParent)
    : photos);
  const categories = $derived(unique(galleryPhotos.map((photo) => photo.imageTopic)));
  const people = $derived(unique(galleryPhotos.flatMap(photoNames)));
  const visiblePhotos = $derived(galleryPhotos.filter(({ entry }) => visibility === 'all' ||
    (visibility === 'open' ? !entry.hidden : vaultUnlocked && entry.hidden)));
  const faceGroups = $derived(summarizeFaces(visiblePhotos));
  const availableSubjects = $derived(subjectSection === 'pets' ? summarizeAnimals(visiblePhotos) : faceGroups);
  const editableSubjects = $derived(availableSubjects.filter(isEditableGroup));
  const groupDestinations = $derived(editableSubjects.filter(
    (item) => groupEdit?.selection.length !== 1 || item.id !== groupEdit.selection[0].id));
  const subject = $derived(subjectSection ? availableSubjects.find((group) => group.id === subjectId) : undefined);
  const formats = $derived(unique(galleryPhotos.map((photo) => extension(photo.entry.name))));
  const hasFilters = $derived(Boolean(category || person || faceGroup || format || mediaType));
  const matchingPhotos = $derived.by(() => {
    if (!hasFilters && !terms.length) return visiblePhotos;
    return visiblePhotos.filter((photo) => {
      if (category === 'unclassified' ? photo.imageTopic : category && category !== `topic:${fold(photo.imageTopic)}`) return false;
      const visibleFaces = photo.faces.filter((face) => !face.hidden);
      if (faceGroup === 'any' ? !visibleFaces.length : faceGroup && !visibleFaces.some((face) => face.groupId === faceGroup)) return false;
      const names = photoNames(photo);
      if (person && !names.some((name) => fold(name) === person)) return false;
      const suffix = extension(photo.entry.name);
      if (format && suffix !== format) return false;
      if (mediaType && (mediaType === 'images' ? !imageExtensions.includes(suffix) : !videoExtensions.includes(suffix))) return false;
      if (!terms.length || visualIds.has(photo.entry.entryId)) return true;
      const petNames = photo.pets.filter((pet) => !pet.hidden).map((pet) => pet.groupName);
      const metadata = fold([photo.path, photo.imageTopic, ...photo.tags, ...names, ...photo.animalTypes, ...petNames].join(' '));
      return terms.every((term) => metadata.includes(term));
    });
  });
  const subjects = $derived.by(() => {
    if (!subjectSection || matchingPhotos === visiblePhotos) return availableSubjects;
    const labels = new Map(availableSubjects.map(({ id, label }) => [id, label]));
    const matches = subjectSection === 'pets' ? summarizeAnimals(matchingPhotos) : summarizeFaces(matchingPhotos);
    return matches.map((group) => ({ ...group, label: labels.get(group.id) ?? group.label }));
  });
  const selectedSubjects = $derived(subjects.filter((item): item is EditableSubjectGroup => selectedGroups.has(item.id) && isEditableGroup(item)));
  const filtered = $derived.by(() => {
    const selected = subject;
    const matches = !subjectSection ? matchingPhotos : !selected ? [] : matchingPhotos.filter((photo) =>
      subjectSection === 'people'
        ? photo.faces.some((face) => !face.hidden && face.groupId === selected.id)
        : selected.faceId
          ? photo.pets.some((pet) => !pet.hidden && pet.groupId === selected.id)
          : photo.animalTypes.includes(selected.id) && !photo.pets.some((pet) => pet.animalType === selected.id));
    return matches.map(({ entry, date }) => ({ entry, date }));
  });
  const mediaCount = $derived(filtered.some(({ entry }) => videoExtensions.includes(extension(entry.name))) ? 'media item' : 'photo');
  const resetKey = $derived(JSON.stringify([query, category, person, faceGroup, format, mediaType, visibility, includeVisual, refreshCount, subjectSection, subjectId]));

  $effect(() => { items = filtered; });
  $effect(() => { void previewEntry?.entryId; untrack(resetPreview); });
  $effect(() => { void subjectSection; subjectId = ''; });
  $effect(() => { void resetKey; untrack(clearGroupSelection); });
  $effect(() => {
    if (groupDialog && !groupDialog.open) groupDialog.showModal();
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

  type SubjectGroup = { id: string; label: string; photos: number; entry: Entry; faceId?: string; named?: boolean };
  type EditableSubjectGroup = SubjectGroup & { faceId: string };
  type GroupAction = 'rename' | 'ungroup' | 'merge' | 'merge-existing';

  function isEditableGroup(group: SubjectGroup): group is EditableSubjectGroup {
    return !!group.faceId;
  }

  function clearGroupSelection() {
    selectedGroups.clear();
    groupAnchor = '';
    selectingGroups = false;
  }

  function clickSubject(group: SubjectGroup, event: MouseEvent) {
    if (!isEditableGroup(group) || !(selectingGroups || event.ctrlKey || event.metaKey || event.shiftKey)) {
      selectSubject(group.id);
      return;
    }
    const anchor = event.shiftKey ? subjects.findIndex(({ id }) => id === groupAnchor) : -1;
    const current = subjects.findIndex(({ id }) => id === group.id);
    if (anchor >= 0 && current >= 0) {
      for (const item of subjects.slice(Math.min(anchor, current), Math.max(anchor, current) + 1)) {
        if (isEditableGroup(item)) selectedGroups.add(item.id);
      }
      return;
    }
    if (selectedGroups.has(group.id)) selectedGroups.delete(group.id);
    else selectedGroups.add(group.id);
    groupAnchor = group.id;
  }

  function openGroupMenu(group: SubjectGroup, event: (KeyboardEvent | MouseEvent) & { currentTarget: HTMLButtonElement }) {
    if (!isEditableGroup(group) || groupRequest) return;
    if (event instanceof KeyboardEvent && event.key !== 'ContextMenu' && !(event.shiftKey && event.key === 'F10')) return;
    const selection = selectedGroups.has(group.id)
      ? selectedSubjects
      : [group];
    event.preventDefault();
    groupMenu = {
      group, selection, anchor: event.currentTarget,
      point: event instanceof MouseEvent ? { x: event.clientX, y: event.clientY } : undefined
    };
  }

  function editGroup(group: EditableSubjectGroup, action: GroupAction, selection: EditableSubjectGroup[] = [group]) {
    groupMenu = undefined;
    groupName = group.named ? group.label : selection.find((item) => item.named)?.label ?? '';
    groupTarget = '';
    groupError = '';
    groupEdit = { group, action, selection };
  }

  async function saveGroup(event: SubmitEvent) {
    event.preventDefault();
    if (!groupEdit || groupRequest) return;
    let { group } = groupEdit;
    const { action, selection } = groupEdit;
    const name = groupName.trim();
    if ((action === 'rename' || action === 'merge') && !name) return;
    let change: MessageInitShape<typeof UpdatePhotoFaceRequestSchema>['change'];
    switch (action) {
      case 'rename': change = { case: 'groupName', value: name }; break;
      case 'ungroup': change = { case: 'ungroup', value: group.id }; break;
      case 'merge': change = { case: 'mergeGroups', value: { groupIds: selection.map(({ id }) => id), name } }; break;
      case 'merge-existing': {
        const sources = selection.filter(({ id }) => id !== groupTarget);
        if (!sources.length || !groupDestinations.some(({ id }) => id === groupTarget)) return;
        group = sources[0];
        change = { case: 'mergeGroups', value: { groupIds: sources.map(({ id }) => id), targetGroupId: groupTarget } };
        break;
      }
    }
    const request = new AbortController();
    groupRequest = request;
    groupError = '';
    try {
      const { face } = await client.search.updatePhotoFace({
        entryId: group.entry.entryId,
        expectedRevision: group.entry.revision,
        faceId: group.faceId,
        expectedGroupId: action === 'ungroup' ? '' : group.id,
        change
      }, rpcOptions(request.signal));
      if (request.signal.aborted) return;
      if (!face) throw new Error('The server did not return the corrected face.');
      groupEdit = undefined;
      if (action === 'rename') updateFace(face, true);
      else {
        clearGroupSelection();
        refresh();
      }
    } catch (error) {
      if (!request.signal.aborted) groupError = fileError(error);
    } finally {
      if (groupRequest === request) groupRequest = undefined;
    }
  }

  function summarizeFaces(items: Photo[], pets = false): SubjectGroup[] {
    const groups = new SvelteMap<string, { name: string; photos: number; entry: Entry; faceId: string; type: string }>();
    for (const photo of items) {
      const alreadyCounted = new SvelteSet<string>();
      for (const face of pets ? photo.pets : photo.faces) {
        if (!face.groupId || face.hidden || alreadyCounted.has(face.groupId)) continue;
        alreadyCounted.add(face.groupId);
        const group = groups.get(face.groupId);
        if (group) group.photos += 1;
        else groups.set(face.groupId, { name: face.groupName, photos: 1, entry: photo.entry, faceId: face.faceId, type: face.animalType });
      }
    }
    return [...groups].sort(([first], [second]) => first.localeCompare(second))
      .map(([id, group], index) => ({
        ...group, id, label: group.name || `${group.type ? titleType(group.type) : 'Unnamed person'} ${index + 1}`, named: !!group.name
      }))
      .sort((a, b) => Number(b.named) - Number(a.named) || b.photos - a.photos || collator.compare(a.label, b.label));
  }

  function titleType(type: string) {
    return type.charAt(0).toUpperCase() + type.slice(1);
  }

  function summarizeAnimals(items: Photo[]): SubjectGroup[] {
    const groups = new SvelteMap<string, SubjectGroup>();
    for (const photo of items) {
      for (const type of new Set(photo.animalTypes)) {
        if (photo.pets.some((pet) => pet.animalType === type)) continue;
        const group = groups.get(type);
        if (group) group.photos += 1;
        else groups.set(type, { id: type, label: titleType(type), photos: 1, entry: photo.entry });
      }
    }
    return [...summarizeFaces(items, true), ...groups.values()]
      .sort((a, b) => Number(!!b.named) - Number(!!a.named) || b.photos - a.photos || collator.compare(a.label, b.label));
  }

  // Keep the visible page and one page ahead mounted, retaining earlier covers on scroll.
  function bufferSubjects(grid: HTMLUListElement) {
    const viewport = grid.parentElement!;
    let columns = 1;
    let rowHeight = 0;

    function fill() {
      if (!rowHeight || !viewport.clientHeight) return;
      const bottom = viewport.scrollTop + 2 * viewport.clientHeight;
      subjectLimit = Math.max(subjectLimit, columns * Math.ceil(bottom / rowHeight));
    }

    function measure() {
      const tile = grid.firstElementChild;
      if (!tile) return;
      const style = getComputedStyle(grid);
      columns = style.gridTemplateColumns.split(' ').length;
      rowHeight = tile.getBoundingClientRect().height + parseFloat(style.rowGap);
      fill();
    }

    const observer = new ResizeObserver(measure);
    observer.observe(viewport);
    observer.observe(grid);
    viewport.addEventListener('scroll', fill);
    return {
      destroy() {
        observer.disconnect();
        viewport.removeEventListener('scroll', fill);
        subjectLimit = 1;
      }
    };
  }

  function selectSubject(id: string) {
    subjectId = id;
    onSubjectChange();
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
    try {
      await readPhotoPages(source, signal, (batch) => {
        for (const photo of batch) collected.set(photo.entry.entryId, photo);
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
    const updates = new SvelteMap<string, Photo>();
    void readPhotoPages(client, request.signal, (batch) => {
      for (const photo of batch) updates.set(photo.entry.entryId, photo);
    }).then(() => {
      if (request.signal.aborted) return;
      let changed = false;
      const refreshed = photos.map((photo) => {
        const update = updates.get(photo.entry.entryId);
        if (!update || update.entry.revision !== photo.entry.revision) return photo;
        if (update.entry.faceMatchingDisabled === photo.entry.faceMatchingDisabled
          && update.entry.faceMatchingDisabledByParent === photo.entry.faceMatchingDisabledByParent
          && update.captureDate === photo.captureDate
          && update.animalTypes.join() === photo.animalTypes.join()
          && JSON.stringify(update.faces) === JSON.stringify(photo.faces)) return photo;
        changed = true;
        return { ...photo, entry: update.entry, captureDate: update.captureDate, date: update.date, faces: update.faces, animalTypes: update.animalTypes };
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
    metadataRequest?.abort();
    const field = updated.animalType ? 'pets' : 'faces';
    photos = photos.map((photo) => {
      if (!photo[field].some((face) => face.faceId === updated.faceId || (renamed && face.groupId === updated.groupId))) return photo;
      const faces = photo[field].map((face) => face.faceId === updated.faceId ? updated
        : renamed && face.groupId === updated.groupId ? { ...face, groupName: updated.groupName } : face);
      return { ...photo, [field]: faces };
    });
  }

  onDestroy(() => {
    peopleRequest?.abort();
    groupRequest?.abort();
    metadataRequest?.abort();
  });
</script>

{#snippet controls()}
  <label class="drive-header-search">
    <Icon name="search" size={17} />
    <input type="search" bind:this={field} bind:value={query} maxlength="256" aria-label="Search photos" placeholder="Search" />
  </label>
  <button class="drive-semantic-toggle photo-match" type="button" aria-label="Match image content" title="Match image content"
    aria-pressed={includeVisual} onclick={() => { includeVisual = !includeVisual; }}><Icon name="sparkles" size={18} /></button>
  <MobileOptions label="Photo filters" always active={hasFilters || visibility !== 'all'}>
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
    {@render visibilityControl()}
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

{#snippet visibilityControl()}
  <label class="filter">
    Visibility
    <select bind:value={visibility}>
      <option value="all">All</option>
      <option value="open">Open</option>
      <option value="vaulted">Vaulted</option>
    </select>
  </label>
  {#if visibility === 'vaulted' && !vaultUnlocked}<p class="gallery-error" role="status">Unlock the vault to view vaulted media.</p>{/if}
{/snippet}

{#snippet footer(selected: number)}
  <div class="drive-footer-details photo-footer">
    {#if searchError}<span role="status">Content search is unavailable. Showing metadata matches.</span>{/if}
    {#if pending || searching}
      <LoadingSpinner label={pending ? 'Discovering photos' : 'Searching photos'} />
    {:else if subjectSection && !subject}
      <span role="status">{subjects.length.toLocaleString()} {subjectSection === 'people'
        ? (subjects.length === 1 ? 'person' : 'people') : (subjects.length === 1 ? 'pet group' : 'pet groups')}</span>
    {:else}
      <span role="status">{filtered.length.toLocaleString()} {mediaCount}{filtered.length === 1 ? '' : 's'}{selected ? ` (${selected} selected)` : ''}</span>
    {/if}
  </div>
{/snippet}

{#snippet gallery(canvas: Snippet)}
<section class="gallery" aria-label="Photo gallery" aria-busy={pending}>
  {#if loadError}
    <p class="gallery-error" role="alert">{loadError} <button type="button" onclick={refresh}>Try again</button></p>
  {/if}
  {#if subjectSection && !subject}
    {#if !pending && !searching && !subjects.length && !loadError}
      <p class="drive-placeholder">{availableSubjects.length ? (subjectSection === 'people' ? 'No people match these filters.' : 'No pets match these filters.')
        : (subjectSection === 'people' ? 'No people detected in this view.' : 'No animals detected in this view.')}</p>
    {:else}
      {#if subjects.some(isEditableGroup)}
        <div class="subject-heading">
          <button type="button" class="subject-back" aria-pressed={selectingGroups}
            onclick={() => { if (selectingGroups) clearGroupSelection(); else selectingGroups = true; }}>
            {subjectSection === 'people' ? 'Select people' : 'Select pets'}
          </button>
          {#if selectedSubjects.length > 1}
            <button type="button" class="subject-back" onclick={() => editGroup(selectedSubjects[0], 'merge', selectedSubjects)}>Merge selected</button>
          {/if}
          {#if selectedSubjects.length && editableSubjects.length > 1}
            <button type="button" class="subject-back" onclick={() => editGroup(selectedSubjects[0], 'merge-existing', selectedSubjects)}>Merge into existing group</button>
          {/if}
        </div>
      {/if}
      <div class="subject-gallery" aria-label={subjectSection === 'people' ? 'Detected people' : 'Detected animals'}>
        <ul class="subject-grid face-tile-grid" use:bufferSubjects>
          {#each subjects.slice(0, subjectLimit) as group (group.id)}
            {@const count = group.photos.toLocaleString()}
            <li>
              <button type="button" class="face-tile" aria-label={`${group.label}, ${count} ${group.photos === 1 ? 'file' : 'files'}`}
                aria-pressed={isEditableGroup(group) ? selectedGroups.has(group.id) : undefined}
                aria-haspopup={isEditableGroup(group) ? 'menu' : undefined}
                onclick={(event) => clickSubject(group, event)}
                oncontextmenu={(event) => openGroupMenu(group, event)}
                onkeydown={(event) => openGroupMenu(group, event)}>
                <PhotoSubjectCover {client} entry={group.entry} faceId={group.faceId} pet={subjectSection === 'pets'} />
                <span class="face-tile-caption with-count">
                  <span class="face-tile-count">{count}</span>
                  <span class="face-tile-name" title={group.label}>{group.label}</span>
                </span>
              </button>
            </li>
          {/each}
        </ul>
      </div>
    {/if}
  {:else}
    {#if subject}
      <div class="subject-heading">
        <button class="subject-back" type="button" onclick={() => selectSubject('')}>
          <Icon name="back" size={16} />{subjectSection === 'people' ? 'All people' : 'All pets'}
        </button>
        <h2>{subject.label}</h2>
      </div>
    {/if}
    {#if !filtered.length && !pending && !searching && !loadError}
      <p class="drive-placeholder">{photos.length ? 'No photos match these filters.' : 'No photos have been discovered in this workspace.'}</p>
    {/if}
    {@render canvas()}
  {/if}
</section>
{/snippet}

{#snippet mediaPreview()}
{#if previewEntry}
  <Preview {client} onFaceChange={updateFace} entry={active?.entry ?? previewEntry} load={client.content} bind:busy={previewBusy}
    photoFullscreen={!infoOnly} {infoOnly} modal={infoOnly && infoModal} path={infoOnly ? active?.path : undefined}
    gifPlayback={infoOnly ? 'off' : gifPlayback} {previous} {next} {onClose} {onDownload} onOpenFolder={onOpenFile} {onOpenFile}>
    {#snippet extraDetails()}
      {#if active}
      <section class="photo-details" aria-label="Photo classification">
        {#if !infoOnly}<p title={active.path}>{active.path}</p>{/if}
        {#if active.captureDate}<p>Captured · {active.captureDate}</p>{/if}
        {#if active.tags.length}<p>Tags · {active.tags.join(', ')}</p>{/if}
        {#if active.animalTypes.length}<p>Animals · {active.animalTypes.join(', ')}</p>{/if}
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
      </section>
      {/if}
    {/snippet}
  </Preview>
{/if}
{/snippet}

{@render children({ controls, gallery, preview: mediaPreview, footer, key: resetKey, canSelectDays: !pending && !loadError && (!subjectSection || !!subject) })}

{#if groupMenu}
  {#key groupMenu}
    {@const group = groupMenu.group}
    {@const selection = groupMenu.selection}
    <ContextMenu target={groupMenu} label={selection.length > 1 ? (subjectSection === 'pets' ? 'Actions for selected pets' : 'Actions for selected people') : `Actions for ${group.label}`}
      onDismiss={() => { groupMenu = undefined; }}>
      {#snippet children(close)}
        {#if selection.length > 1}
          <button type="button" role="menuitem" tabindex="-1" onclick={() => { close(); editGroup(group, 'merge', selection); }}>
            Merge into named group
          </button>
        {:else}
          <button type="button" role="menuitem" tabindex="-1" onclick={() => { close(); editGroup(group, 'rename'); }}>
            <Icon name="rename" size={16} /> Rename
          </button>
          {#if group.named}
            <button type="button" role="menuitem" tabindex="-1" onclick={() => { close(); editGroup(group, 'ungroup'); }}>
              <Icon name="scissors" size={16} /> Ungroup
            </button>
          {/if}
        {/if}
        {#if editableSubjects.length > 1}
          <button type="button" role="menuitem" tabindex="-1" onclick={() => { close(); editGroup(group, 'merge-existing', selection); }}>
            Merge into existing group
          </button>
        {/if}
      {/snippet}
    </ContextMenu>
  {/key}
{/if}

{#if groupEdit}
  <dialog class="drive-dialog" bind:this={groupDialog} aria-labelledby={groupDialogTitle}
    oncancel={(event) => { event.preventDefault(); if (!groupRequest) groupEdit = undefined; }}>
    <form onsubmit={saveGroup}>
      <h2 id={groupDialogTitle}>{groupEdit.action === 'merge-existing' ? 'Merge into existing group'
        : groupEdit.action === 'merge' ? (subjectSection === 'pets' ? 'Merge pet groups' : 'Merge face groups')
        : groupEdit.action === 'rename' ? (subjectSection === 'pets' ? 'Rename pet group' : 'Rename face group')
        : (subjectSection === 'pets' ? 'Ungroup pets' : 'Ungroup faces')}</h2>
      {#if groupEdit.action === 'merge-existing'}
        <label for={`${groupDialogTitle}-target`}>Destination group</label>
        <select id={`${groupDialogTitle}-target`} bind:value={groupTarget} required disabled={!!groupRequest}>
          <option value="" disabled>Choose a group</option>
          {#each groupDestinations as target (target.id)}
            <option value={target.id}>{target.label} · {target.photos.toLocaleString()} {target.photos === 1 ? 'file' : 'files'}</option>
          {/each}
        </select>
      {:else if groupEdit.action !== 'ungroup'}
        {#if groupEdit.action === 'merge'}<p>Merge the faces you can access from {groupEdit.selection.length} selected groups.</p>{/if}
        <label for={`${groupDialogTitle}-name`}>Group name</label>
        <input id={`${groupDialogTitle}-name`} bind:value={groupName} type="text" maxlength="48" required disabled={!!groupRequest} />
      {:else}
        <p>Separate the faces you can access in “{groupEdit.group.label}” into individual unnamed entries?</p>
      {/if}
      {#if groupError}<p class="drive-gate-error" role="alert">{groupError}</p>{/if}
      <div class="drive-dialog-actions">
        <button type="button" disabled={!!groupRequest} onclick={() => { groupEdit = undefined; }}>Cancel</button>
        <button type="submit" class="drive-primary" disabled={!!groupRequest
          || (groupEdit.action === 'merge-existing' ? !groupTarget : groupEdit.action !== 'ungroup' && !groupName.trim())}>
          {groupRequest ? 'Working…' : groupEdit.action === 'merge' || groupEdit.action === 'merge-existing' ? 'Merge'
            : groupEdit.action === 'rename' ? 'Save name' : 'Ungroup'}
        </button>
      </div>
    </form>
  </dialog>
{/if}

<style>
  .gallery { display: flex; flex: 1; min-height: 0; flex-direction: column; }
  .subject-gallery { flex: 1; min-height: 0; overflow: auto; padding: 1rem .25rem; }
  .subject-grid { list-style: none; padding: 0; margin: 0 0 .75rem; }
  .subject-grid li { min-width: 0; }
  .subject-back { display: inline-flex; gap: .35rem; align-items: center; padding: .4rem .55rem; background: var(--drive-surface); border: 1px solid var(--drive-border); border-radius: .4rem; cursor: pointer; }
  .subject-heading { display: flex; flex: none; flex-wrap: wrap; align-items: center; gap: .55rem; margin: .5rem .25rem; }
  .subject-heading h2 { margin: 0; font-size: 1rem; overflow-wrap: anywhere; min-width: 0; }
  .controls { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: .65rem; align-items: end; }
  .filter { display: grid; min-width: 0; gap: .2rem; color: var(--drive-muted); font-size: .75rem; }
  input, select, textarea, button { color: var(--drive-text); font: inherit; }
  select, textarea, .photo-actions button, .gallery-error button { background: var(--drive-surface); border: 1px solid var(--drive-border); border-radius: .4rem; padding: .42rem .5rem; }
  select { width: 100%; }
  .photo-match { width: 2.5rem; height: 2.5rem; border-radius: .48rem; }
  .photo-footer { display: grid; justify-items: end; text-align: right; gap: .15rem; }
  .gallery-error { color: var(--drive-text); font-size: .85rem; }
  .photo-details { display: grid; gap: .35rem; padding: .45rem 1rem; color: var(--drive-muted); font-size: .83rem; }
  .photo-details p { margin: 0; overflow-wrap: anywhere; }
  .photo-details label { display: grid; gap: .25rem; }
  .photo-details textarea { width: 100%; box-sizing: border-box; resize: vertical; }
  .photo-actions { display: flex; flex-wrap: wrap; align-items: center; gap: .35rem; margin-top: .3rem; }
</style>
