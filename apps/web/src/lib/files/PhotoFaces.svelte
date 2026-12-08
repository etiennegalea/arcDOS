<script lang="ts">
  import { tick } from 'svelte';
  import { type Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { PhotoFace, UpdatePhotoFaceRequest } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';

  let { client, entry, faces, groups, activeId = $bindable(''), onChange }: {
    client: FileClient;
    entry: Entry;
    faces: PhotoFace[];
    groups: { id: string; label: string }[];
    activeId?: string;
    onChange: (face: PhotoFace, renamed: boolean) => void;
  } = $props();

  let action = $state<'name' | 'move' | 'separate' | 'visibility'>('name');
  let groupName = $state('');
  let destination = $state('');
  let form = $state<HTMLFormElement>();
  let error = $state('');
  let request = $state.raw<AbortController>();
  const active = $derived(faces.find((face) => face.faceId === activeId) ?? faces[0]);
  const names = $derived(new Map(groups.map((group) => [group.id, group.label])));

  $effect(() => {
    const current = active;
    reset(current);
  });

  $effect(() => () => request?.abort());

  function reset(face: PhotoFace | undefined) {
    groupName = face?.groupName ?? '';
    destination = '';
    action = 'name';
    error = '';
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

{#if active}
  <form bind:this={form} onsubmit={save} aria-label="Face corrections">
    <label>
      Detected face
      <select value={active.faceId} disabled={!!request} onchange={(event) => { activeId = event.currentTarget.value; }}>
        {#each faces as face, index (face.faceId)}
          <option value={face.faceId}>
            {index + 1} · {face.hidden ? 'Hidden' : names.get(face.groupId) ?? 'Unassigned'}
          </option>
        {/each}
      </select>
    </label>
    <label>
      Correction
      <select bind:value={action} disabled={!!request}>
        <option value="name">Name this group</option>
        <option value="move">Move to another group</option>
        <option value="separate">Start a separate group</option>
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
  form { display: flex; flex-wrap: wrap; align-items: end; gap: .35rem .5rem; }
  label { display: grid; min-width: 0; gap: .25rem; }
  input, select, button { max-width: 100%; padding: .38rem .5rem; color: var(--drive-text); background: var(--drive-surface); border: 1px solid var(--drive-border); border-radius: .4rem; font: inherit; }
  button { cursor: pointer; }
  p { flex: 1 0 100%; margin: 0; color: var(--drive-text); }
</style>
