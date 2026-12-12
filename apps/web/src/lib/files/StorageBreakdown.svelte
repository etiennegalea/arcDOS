<script lang="ts">
  import { onMount } from 'svelte';
  import { SvelteMap } from 'svelte/reactivity';
  import type { Workspace } from '../gen/arcdos/files/v1/files_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import { fileType } from './file-types';

  let { client, disk, workspaces, onClose }: {
    client: FileClient;
    disk: Workspace;
    workspaces: Workspace[];
    onClose: () => void;
  } = $props();

  let dialog: HTMLDialogElement;
  let pending = $state(true);
  let error = $state('');
  let fileSizes = $state.raw<Map<string, bigint>>(new Map());
  const titleId = $props.id();
  const colors: Record<string, string> = {
    Images: '#4673c4', Video: '#9364bd', Audio: '#bd6352', Documents: '#2a8b73',
    Code: '#4d8caa', Archives: '#b67b32', Other: '#748199',
    'Other disk usage': '#788278', Available: 'var(--drive-border)'
  };
  const slices = $derived.by(() => {
    const total = [...fileSizes.values()].reduce((sum, size) => sum + size, 0n);
    const used = disk.capacityAvailable ? disk.usedBytes : total;
    const available = disk.capacityAvailable ? disk.availableBytes : 0n;
    const scale = total > used ? Number(used) / Number(total) : 1;
    const all = [...fileSizes]
      .sort(([, a], [, b]) => a > b ? -1 : a < b ? 1 : 0)
      .map(([label, size]) => ({ label, size, weight: Number(size) * scale }));
    if (used > total) all.push({ label: 'Other disk usage', size: used - total, weight: Number(used - total) });
    if (available > 0n) all.push({ label: 'Available', size: available, weight: Number(available) });
    const combined = Number(used + available);
    return all.map((slice) => ({ ...slice, percent: combined ? slice.weight / combined * 100 : 0 }));
  });

  function bytes(value: bigint) {
    const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB', 'EB'];
    let index = 0;
    let size = Number(value);
    while (size >= 1000 && index < units.length - 1) { size /= 1000; index++; }
    return `${size.toLocaleString(undefined, { maximumFractionDigits: 1 })} ${units[index]}`;
  }

  onMount(() => {
    const modal = dialog;
    modal.showModal();
    const request = new AbortController();
    void Promise.all(workspaces.map((space) => client.forWorkspace(space.defaultWorkspace ? '' : space.workspaceId)
      .files.getStorageBreakdown({}, rpcOptions(request.signal))))
      .then((results) => {
        if (request.signal.aborted) return;
        const groups = new SvelteMap<string, bigint>();
        for (const result of results) {
          for (const item of result.fileTypes) {
            const type = fileType(item.extension);
            groups.set(type, (groups.get(type) ?? 0n) + item.sizeBytes);
          }
        }
        fileSizes = groups;
      }).catch((failure) => {
        if (!request.signal.aborted) error = fileError(failure);
      }).finally(() => {
        if (!request.signal.aborted) pending = false;
      });
    return () => { request.abort(); modal.close(); };
  });
</script>

<dialog class="drive-dialog breakdown" bind:this={dialog} aria-labelledby={titleId}
  oncancel={(event) => { event.preventDefault(); onClose(); }}>
  <h2 id={titleId}>{disk.name} storage</h2>
  {#if disk.capacityAvailable}
    <p>{bytes(disk.usedBytes)} used · {bytes(disk.availableBytes)} available</p>
  {/if}
  {#if pending}
    <p role="status">Calculating usage by file type…</p>
  {:else if error}
    <p class="drive-gate-error" role="alert">{error}</p>
  {:else if slices.length}
    <div class="usage-bar" role="img" aria-label="Storage usage by file type">
      {#each slices as slice (slice.label)}
        <span style:background={colors[slice.label]} style:width={`${slice.percent}%`}></span>
      {/each}
    </div>
    <dl>
      {#each slices as slice (slice.label)}
        <div>
          <dt><span style:background={colors[slice.label]}></span>{slice.label}</dt>
          <dd>{bytes(slice.size)}</dd>
        </div>
      {/each}
    </dl>
    <p class="explanation">File types reflect discovered files you can access. File sizes can differ from physical disk usage.</p>
  {:else}
    <p>No files have been counted yet.</p>
  {/if}
  <div class="drive-dialog-actions"><button type="button" onclick={onClose}>Done</button></div>
</dialog>

<style>
  .breakdown { width: min(32rem, calc(100vw - 2rem)); }
  .usage-bar { display: flex; height: 1rem; margin-block: 1rem; overflow: hidden; border-radius: .4rem; background: var(--drive-border); }
  .usage-bar span { box-sizing: border-box; border-inline-end: 1px solid var(--drive-surface); }
  dl { display: grid; gap: .55rem; margin: 0 0 1rem; }
  dl div { display: flex; justify-content: space-between; gap: .65rem; }
  dt { display: flex; align-items: center; gap: .5rem; }
  dt span { width: .72rem; height: .72rem; border-radius: .18rem; }
  dd { margin: 0; font-variant-numeric: tabular-nums; }
  .explanation { color: var(--drive-muted); font-size: .8rem; }
</style>
