<script lang="ts">
  import { page } from '$app/state';
  import { untrack } from 'svelte';
  import type { Workspace } from '../gen/arcdos/files/v1/files_pb';
  import { fileError, rpcOptions, vaultChannelName, type FileClient } from './client';
  import Icon from './Icon.svelte';

  let { client, selectedId = '', onVaultStatus, onSpaces, onDisk, onSelect }: {
    client: FileClient;
    selectedId?: string;
    onSpaces: (spaces: Workspace[]) => void;
    onDisk: (disk: Workspace, sharing: Workspace[]) => void;
    onVaultStatus: (enabled: boolean, unlocked: boolean) => void;
    onSelect: (workspace: Workspace, updateUrl?: boolean) => Promise<void>;
  } = $props();
  let spaces = $state.raw<Workspace[]>([]);
  let loaded = $state(false);
  let unavailable = $state(false);
  let navigating = $state(false);
  let error = $state('');
  const diskId = (space: Workspace) => space.storageId || space.workspaceId;
  // Prefer the first configured workspace (My files) as the label for a shared disk.
  const disks = $derived([...new Map([...spaces].reverse().map((space) => [diskId(space), space])).values()].reverse());

  $effect(() => {
    const api = client.workspaces;
    const controller = new AbortController();
    const channel = typeof BroadcastChannel === 'function' ? new BroadcastChannel(vaultChannelName) : undefined;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let requestId = 0;
    async function poll() {
      if (document.hidden || controller.signal.aborted) return;
      const request = ++requestId;
      try {
        const result = await api.listWorkspaces({}, rpcOptions(controller.signal));
        if (controller.signal.aborted || request !== requestId) return;
        spaces = result.workspaces.filter((space) => !space.secure);
        onSpaces(spaces);
        onVaultStatus(result.secureWorkspaceEnabled, result.vaultUnlocked);
        loaded = true;
        unavailable = false;
      } catch {
        if (!controller.signal.aborted && request === requestId) unavailable = true;
      } finally {
        if (!controller.signal.aborted && request === requestId) timer = setTimeout(poll, 30_000);
      }
    }
    const refresh = () => {
      clearTimeout(timer);
      void poll();
    };
    document.addEventListener('visibilitychange', refresh);
    window.addEventListener('focus', refresh);
    channel?.addEventListener('message', refresh);
    void poll();
    return () => {
      controller.abort();
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', refresh);
      window.removeEventListener('focus', refresh);
      channel?.close();
    };
  });

  $effect(() => {
    if (!loaded || navigating) return;
    const requested = (page.shallow?.url ?? page.url).searchParams.get('workspace') ?? '';
    const current = spaces.find((space) => space.workspaceId === selectedId);
    if (requested === selectedId || (!requested && (!selectedId || current?.defaultWorkspace))) return;
    const target = spaces.find((space) => requested ? space.workspaceId === requested : space.defaultWorkspace);
    if (target) untrack(() => { void select(target, false); });
    else untrack(() => { error = 'This workspace is unavailable.'; });
  });

  async function select(space: Workspace, updateUrl = true) {
    navigating = true;
    error = '';
    try { await onSelect(space, updateUrl); }
    catch (failure) { error = fileError(failure); }
    finally { navigating = false; }
  }

  function bytes(value: bigint) {
    const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
    let scale = 1n;
    let index = 0;
    while (value >= scale * 1_000n && index < units.length - 1) { scale *= 1_000n; index++; }
    return `${(Number(value * 10n / scale) / 10).toLocaleString(undefined, { maximumFractionDigits: 1 })} ${units[index]}`;
  }
</script>

{#if spaces.length > 1}
  <section class="workspace-storage" aria-label="Storage workspaces">
    <nav aria-label="Storage workspaces">
      {#each spaces as space (space.workspaceId)}
        <button type="button" class:drive-current={selectedId === space.workspaceId || (!selectedId && space.defaultWorkspace)}
          disabled={navigating} onclick={() => select(space)}>
          <Icon name="drive" size={16} /><span>{space.name}</span>
        </button>
      {/each}
    </nav>
  </section>
{/if}
{#if error}<p class="drive-gate-error" role="alert">{error}</p>{/if}

<div class="workspace-disks" role="group" aria-label="Disk usage">
  {#if disks.length || unavailable}
    {#each disks as disk (disk.storageId || disk.workspaceId)}
      <button type="button" class="workspace-disk" aria-label={`View ${disk.name} storage breakdown`} aria-haspopup="dialog"
        onclick={() => onDisk(disk, spaces.filter((space) => diskId(space) === diskId(disk)))}>
        <Icon name="drive" size={16} />
        <div>
          <span class="workspace-disk-name">{disk.name}</span>
          {#if disk.capacityAvailable && disk.totalBytes > 0n}
            <progress aria-label={`${disk.name} disk usage`} value={Number(disk.usedBytes) / Number(disk.totalBytes) * 100} max="100"></progress>
            <small>{bytes(disk.usedBytes)} of {bytes(disk.totalBytes)} used</small>
          {:else}<small>Capacity unavailable</small>{/if}
        </div>
      </button>
    {/each}
    {#if unavailable}<small role="status">Storage usage unavailable</small>{/if}
  {/if}
</div>

<style>
  .workspace-storage { display: grid; gap: .5rem; margin-top: .5rem; min-width: 0; }
  .workspace-storage nav { max-height: min(25dvh, 12rem); overflow-y: auto; }
  .workspace-disks { display: grid; gap: .85rem; margin-top: auto; color: var(--drive-muted); }
  .workspace-disks:not(:empty) { max-height: min(28dvh, 15rem); padding: .65rem .45rem 0; overflow-y: auto; }
  .workspace-disk {
    display: flex; gap: .45rem; align-items: start; padding: .3rem; text-align: left;
    border: 0; border-radius: .35rem; background: transparent; color: inherit; font: inherit; font-size: .8rem; cursor: pointer;
  }
  .workspace-disk:hover { background: var(--drive-hover); }
  .workspace-disk:focus-visible { outline: 2px solid var(--drive-accent); outline-offset: -2px; }
  .workspace-disk > div { flex: 1; min-width: 0; }
  .workspace-disk-name { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--drive-text); }
  progress { --disk-accent: var(--drive-accent); display: block; width: 100%; height: 4px; margin: .35rem 0; border: 0; border-radius: 2px; overflow: hidden; background: var(--drive-border); accent-color: var(--disk-accent); }
  progress::-webkit-progress-bar { background: var(--drive-border); }
  progress::-webkit-progress-value { background: var(--disk-accent); }
  progress::-moz-progress-bar { background: var(--disk-accent); }
  small { font-size: .68rem; }
</style>
