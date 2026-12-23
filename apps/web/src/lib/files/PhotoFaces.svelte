<script lang="ts">
  import { tick } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import { type Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { PhotoFace, UpdatePhotoFaceRequest } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';

  let { client, entry, faces, groups, imageUrl, imageWidth, imageHeight, activeId = $bindable(''), onChange }: {
    client: FileClient;
    entry: Entry;
    faces: PhotoFace[];
    groups: { id: string; label: string }[];
    imageUrl?: string;
    imageWidth: number;
    imageHeight: number;
    activeId?: string;
    onChange: (face: PhotoFace, renamed: boolean) => void;
  } = $props();

  let action = $state<'name' | 'move' | 'separate' | 'visibility'>('name');
  let groupName = $state('');
  let destination = $state('');
  let form = $state<HTMLFormElement>();
  let error = $state('');
  let request = $state.raw<AbortController>();
  let crops = $state.raw<SvelteMap<string, string>>(new SvelteMap());
  const clipId = $props.id();
  const active = $derived(faces.find((face) => face.faceId === activeId));

  $effect(() => {
    const current = active;
    reset(current);
  });

  $effect(() => () => request?.abort());

  $effect(() => {
    const urls = new SvelteMap<string, string>();
    for (const face of faces) {
      if (face.thumbnail.length) {
        const blob = new Blob([new Uint8Array(face.thumbnail).buffer], { type: 'image/jpeg' });
        urls.set(face.faceId, URL.createObjectURL(blob));
      }
    }
    crops = urls;
    return () => { for (const url of urls.values()) URL.revokeObjectURL(url); };
  });

  function reset(face: PhotoFace | undefined) {
    groupName = face?.groupName ?? '';
    destination = '';
    action = 'name';
    error = '';
  }

  function paddedCrop(face: PhotoFace) {
    const horizontalMargin = (face.right - face.left) * .12;
    const verticalMargin = (face.bottom - face.top) * .12;
    const left = Math.max(0, face.left - horizontalMargin);
    const top = Math.max(0, face.top - verticalMargin);
    const right = Math.min(1, face.right + horizontalMargin);
    const bottom = Math.min(1, face.bottom + verticalMargin);
    return {
      x: left * imageWidth, y: top * imageHeight,
      width: (right - left) * imageWidth, height: (bottom - top) * imageHeight
    };
  }

  async function save(event: SubmitEvent) {
    event.preventDefault();
    const face = active;
    if (request || !face) return;
    let change: UpdatePhotoFaceRequest['change'];
    switch (action) {
      case 'name': change = { case: 'groupName', value: groupName.trim() }; break;
      case 'move':
        if (!destination) return;
        change = { case: 'moveToGroup', value: destination };
        break;
      case 'separate': change = { case: 'separate', value: true }; break;
      case 'visibility': change = { case: 'hidden', value: !face.hidden }; break;
    }
    const controller = new AbortController();
    request = controller;
    error = '';
    try {
      const result = await client.search.updatePhotoFace({
        entryId: entry.entryId,
        expectedRevision: entry.revision,
        faceId: face.faceId,
        change
      }, rpcOptions(controller.signal));
      if (controller.signal.aborted) return;
      if (!result.face) throw new Error('The server did not return the corrected face.');
      onChange(result.face, change.case === 'groupName');
      await tick();
      form?.querySelector('select')?.focus();
    } catch (failure) {
      if (!controller.signal.aborted) error = fileError(failure);
    } finally {
      if (request === controller) request = undefined;
    }
  }
</script>

<div class="face-grid" aria-label="Detected faces">
  {#each faces as face, index (face.faceId)}
    <button type="button" class="face-tile" class:current={face.faceId === activeId} class:hidden-face={face.hidden}
      aria-label={`Face ${index + 1}${face.groupName ? `, ${face.groupName}` : ', ungrouped'}${face.hidden ? ', hidden' : ''}`}
      aria-pressed={face.faceId === activeId} disabled={!!request} onclick={() => { activeId = face.faceId; }}>
      <span class="face-picture">
        {#if !face.sourceLabel && imageUrl && imageWidth && imageHeight}
          {@const crop = paddedCrop(face)}
          {@const clip = `${clipId}-face-${index}`}
          <svg viewBox={`0 0 ${crop.width} ${crop.height}`} preserveAspectRatio="xMidYMid meet" aria-hidden="true">
            <defs><clipPath id={clip}><rect width={crop.width} height={crop.height} /></clipPath></defs>
            <image href={imageUrl} x={-crop.x} y={-crop.y} width={imageWidth} height={imageHeight} clip-path={`url(#${clip})`} />
          </svg>
        {:else if crops.has(face.faceId)}
          <img src={crops.get(face.faceId)} alt="" />
        {:else}
          <span aria-hidden="true">{index + 1}</span>
        {/if}
      </span>
      {#if face.groupName}<span class="face-name" title={face.groupName}>{face.groupName}</span>{/if}
    </button>
  {/each}
</div>

{#if active}
  <form bind:this={form} onsubmit={save} aria-label="Face corrections">
    <h3>Face details</h3>
    {#if active.groupName}<p>{active.groupName}</p>{/if}
    {#if active.sourceLabel}<p>{active.sourceLabel}</p>{/if}
    <label>
      Correction
      <select bind:value={action} disabled={!!request}>
        <option value="name">{active.groupName ? 'Rename group' : 'Name this group'}</option>
        <option value="move">Move to another group</option>
        <option value="separate">Start a new group</option>
        <option value="visibility">{active.hidden ? 'Restore this face' : 'Hide this face'}</option>
      </select>
    </label>
    {#if action === 'name'}
      <label>Group name <input type="text" maxlength="48" bind:value={groupName} disabled={!!request} /></label>
    {:else if action === 'move'}
      <label>
        Destination group
        <select bind:value={destination} disabled={!!request} required>
          <option value="">Choose a group</option>
          {#each groups.filter((group) => group.id !== active?.groupId) as group (group.id)}
            <option value={group.id}>{group.label}</option>
          {/each}
        </select>
      </label>
    {/if}
    <button type="submit" disabled={!!request}>Save face correction</button>
    {#if error}<p role="alert">{error}</p>{/if}
  </form>
{/if}

<style>
  .face-grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(min(100%, 5rem), 1fr)); align-items: start; gap: .6rem; }
  .face-tile { display: grid; min-width: 0; padding: .2rem; }
  .face-picture { display: grid; place-items: center; overflow: hidden; aspect-ratio: 4 / 5; border-radius: .25rem; background: var(--drive-bg); }
  .face-picture svg, .face-picture img { display: block; width: 100%; height: 100%; }
  .face-picture img { object-fit: contain; }
  .face-tile.current { outline: 2px solid var(--drive-accent); outline-offset: 2px; }
  .hidden-face { opacity: .55; }
  .face-name { padding: .25rem .15rem .1rem; font-size: .75rem; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  form { display: grid; gap: .6rem; margin-top: 1rem; }
  h3 { margin: 0; font-size: .95rem; }
  label { display: grid; min-width: 0; gap: .25rem; }
  input, select, button { max-width: 100%; padding: .38rem .5rem; color: var(--drive-text); background: var(--drive-surface); border: 1px solid var(--drive-border); border-radius: .4rem; font: inherit; }
  button { cursor: pointer; }
  button:focus-visible { outline: 2px solid var(--drive-accent); outline-offset: 2px; }
  p { flex: 1 0 100%; margin: 0; color: var(--drive-text); }
</style>
