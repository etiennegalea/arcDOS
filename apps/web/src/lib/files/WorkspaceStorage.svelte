<script lang="ts">
  import { page } from '$app/state';
  import { onDestroy, untrack } from 'svelte';
  import type { Workspace } from '../gen/arcdos/files/v1/files_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';

  let { client, selectedId = '', onSelect }: {
    client: FileClient;
    selectedId?: string;
    onSelect: (workspace?: Workspace, token?: string, updateUrl?: boolean) => Promise<void>;
  } = $props();
  let spaces = $state.raw<Workspace[]>([]);
  let secureEnabled = $state(false);
  let vaultToken = $state('');
  let unlockedWorkspaceId = '';
  let expiresAt = 0;
  let expiry: ReturnType<typeof setTimeout> | undefined;
  let loaded = $state(false);
  let unavailable = $state(false);
  let navigating = $state(false);
  let showUnlock = $state(false);
  let password = $state('');
  let busy = $state(false);
  let error = $state('');
  let dialog = $state<HTMLDialogElement>();
  let alive = true;
  let unlockRequest: AbortController | undefined;
  const secure = $derived(spaces.find((space) => space.secure));
  const disks = $derived([...new Map(spaces.map((space) => [space.storageId || space.workspaceId, space])).values()]);

  $effect(() => {
    const api = client.workspaces;
    const token = vaultToken;
    const controller = new AbortController();
    let timer: ReturnType<typeof setTimeout> | undefined;
    async function poll() {
      if (document.hidden || controller.signal.aborted) return;
      if (token && Date.now() >= expiresAt) { lock(); return; }
      try {
        const result = await api.listWorkspaces({ secureSessionToken: token }, rpcOptions(controller.signal));
        if (controller.signal.aborted || token !== vaultToken) return;
        spaces = result.workspaces;
        secureEnabled = result.secureWorkspaceEnabled;
        loaded = true;
        unavailable = false;
        if (token && !result.workspaces.some((space) => space.secure)) { lock(); return; }
      } catch {
        if (!controller.signal.aborted) unavailable = true;
      } finally {
        if (!controller.signal.aborted) timer = setTimeout(poll, 30_000);
      }
    }
    const visible = () => {
      clearTimeout(timer);
      if (!document.hidden) void poll();
    };
    document.addEventListener('visibilitychange', visible);
    void poll();
    return () => { controller.abort(); clearTimeout(timer); document.removeEventListener('visibilitychange', visible); };
  });

  $effect(() => {
    if (!loaded || navigating) return;
    const requested = (page.shallow?.url ?? page.url).searchParams.get('workspace') ?? '';
    const current = spaces.find((space) => space.workspaceId === selectedId);
    if (requested === selectedId || (!requested && (!selectedId || current?.defaultWorkspace))) return;
    const target = spaces.find((space) => requested ? space.workspaceId === requested : space.defaultWorkspace);
    if (target) untrack(() => { void select(target, false); });
    else if (secureEnabled && !secure) untrack(() => { showUnlock = true; });
    else untrack(() => { error = 'This workspace is unavailable.'; });
  });

  $effect(() => {
    if (!dialog) return;
    if (showUnlock && !dialog.open) dialog.showModal();
    else if (!showUnlock && dialog.open) dialog.close();
  });

  async function select(space: Workspace, updateUrl = true) {
    navigating = true;
    try { await onSelect(space, space.secure ? vaultToken : undefined, updateUrl); }
    catch (failure) { error = fileError(failure); }
    finally { navigating = false; }
  }

  async function unlock(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = '';
    const api = client.workspaces;
    const controller = new AbortController();
    unlockRequest = controller;
    try {
      const result = await api.unlockWorkspace({ password }, rpcOptions(controller.signal));
      if (!alive || api !== client.workspaces) {
        if (result.sessionToken) void api.lockWorkspace({ sessionToken: result.sessionToken }, rpcOptions()).catch(() => undefined);
        return;
      }
      if (!result.workspace || !result.sessionToken) throw new Error('The server returned an invalid unlock response.');
      vaultToken = result.sessionToken;
      unlockedWorkspaceId = result.workspace.workspaceId;
      expiresAt = Date.now() + result.expiresInSeconds * 1_000;
      clearTimeout(expiry);
      expiry = setTimeout(lock, result.expiresInSeconds * 1_000);
      spaces = [...spaces.filter((space) => !space.secure), result.workspace];
      password = '';
      showUnlock = false;
      await select(result.workspace);
    } catch (failure) { if (alive && !controller.signal.aborted) error = fileError(failure); }
    finally { password = ''; busy = false; }
  }

  export function lock() {
    const token = vaultToken;
    const wasSelected = !!unlockedWorkspaceId && selectedId === unlockedWorkspaceId;
    unlockedWorkspaceId = '';
    vaultToken = '';
    clearTimeout(expiry);
    spaces = spaces.filter((space) => !space.secure);
    password = '';
    if (wasSelected) {
      navigating = true;
      void onSelect(spaces.find((space) => space.defaultWorkspace)).finally(() => { navigating = false; });
    }
    if (token) void client.workspaces.lockWorkspace({ sessionToken: token }, rpcOptions()).catch(() => undefined);
  }

  onDestroy(() => {
    alive = false;
    unlockRequest?.abort();
    clearTimeout(expiry);
    if (vaultToken) void client.workspaces.lockWorkspace({ sessionToken: vaultToken }, rpcOptions()).catch(() => undefined);
    vaultToken = '';
    password = '';
  });

  function bytes(value: bigint) {
    const units = ['B', 'KB', 'MB', 'GB', 'TB', 'PB'];
    let scale = 1n;
    let index = 0;
    while (value >= scale * 1_000n && index < units.length - 1) { scale *= 1_000n; index++; }
    return `${(Number(value * 10n / scale) / 10).toLocaleString(undefined, { maximumFractionDigits: 1 })} ${units[index]}`;
  }
</script>

<section class="workspace-storage" aria-label="Storage and secure workspace">
  {#if spaces.length > 1}
    <nav aria-label="Storage workspaces">
      {#each spaces as space (space.workspaceId)}
        <button type="button" class:drive-current={selectedId === space.workspaceId || (!selectedId && space.defaultWorkspace)}
          disabled={navigating} onclick={() => select(space)}>
          <Icon name={space.secure ? 'lock' : 'drive'} size={16} /><span>{space.name}</span>
        </button>
      {/each}
    </nav>
  {/if}
  {#if secureEnabled}
    <button class="workspace-lock" type="button" onclick={() => { error = ''; if (secure) lock(); else showUnlock = true; }}>
      <Icon name="lock" size={16} />{secure ? 'Lock secure workspace' : 'Unlock secure workspace'}
    </button>
  {/if}
  <div class="workspace-disks" aria-label="Disk usage">
    {#each disks as disk (disk.storageId || disk.workspaceId)}
      <div class="workspace-disk">
        <Icon name="drive" size={16} />
        <div>
          <span class="workspace-disk-name">{disk.name}</span>
          {#if disk.capacityAvailable && disk.totalBytes > 0n}
            <progress aria-label={`${disk.name} disk usage`} value={Number(disk.usedBytes) / Number(disk.totalBytes) * 100} max="100"></progress>
            <small>{bytes(disk.usedBytes)} of {bytes(disk.totalBytes)} used</small>
          {:else}<small>Capacity unavailable</small>{/if}
        </div>
      </div>
    {/each}
    {#if unavailable}<small role="status">Storage usage unavailable</small>{/if}
  </div>
</section>

<dialog class="drive-dialog workspace-unlock" bind:this={dialog} aria-labelledby="workspace-unlock-title"
  oncancel={(event) => { event.preventDefault(); if (!busy) { showUnlock = false; password = ''; } }}>
  <form onsubmit={unlock}>
    <h2 id="workspace-unlock-title">Unlock secure workspace</h2>
    <p>Enter the preset password. This workspace locks automatically after 15 minutes.</p>
    <label for="workspace-password">Workspace password</label>
    <input id="workspace-password" type="password" bind:value={password} autocomplete="current-password" maxlength="256" required disabled={busy} />
    {#if error}<p class="drive-gate-error" role="alert">{error}</p>{/if}
    <div class="drive-dialog-actions">
      <button type="button" disabled={busy} onclick={() => { showUnlock = false; password = ''; }}>Cancel</button>
      <button class="drive-primary" type="submit" disabled={busy || !password}>{busy ? 'Unlocking…' : 'Unlock'}</button>
    </div>
  </form>
</dialog>

<style>
  .workspace-storage { margin-top: 1rem; min-width: 0; max-height: calc(100dvh - 20rem); overflow-y: auto; }
  .workspace-lock { display: flex; align-items: center; gap: .45rem; width: 100%; padding: .5rem .3rem; border: 0; background: transparent; color: var(--drive-text); text-align: left; font-size: .79rem; }
  .workspace-disks { display: grid; gap: .85rem; margin-top: .8rem; color: var(--drive-muted); }
  .workspace-disk { display: flex; gap: .45rem; align-items: start; font-size: .8rem; }
  .workspace-disk > div { flex: 1; min-width: 0; }
  .workspace-disk-name { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; color: var(--drive-text); }
  progress { display: block; width: 100%; height: 4px; margin: .35rem 0; border: 0; border-radius: 2px; overflow: hidden; background: var(--drive-border); accent-color: var(--drive-accent); }
  progress::-webkit-progress-bar { background: var(--drive-border); }
  progress::-webkit-progress-value { background: var(--drive-accent); }
  progress::-moz-progress-bar { background: var(--drive-accent); }
  small { font-size: .68rem; }
  form { display: grid; gap: .65rem; }
  input { min-width: 0; padding: .6rem; border: 1px solid var(--drive-border); border-radius: .4rem; background: var(--drive-surface); color: var(--drive-text); }
  @media (max-width: 630px) {
    .workspace-storage { margin-top: .25rem; display: flex; gap: .5rem; align-items: center; flex-wrap: wrap; max-height: 9rem; overflow: auto; }
    .workspace-storage nav { display: flex; flex-wrap: wrap; }
    .workspace-lock { width: auto; font-size: .72rem; }
    .workspace-disks { display: flex; gap: .8rem; margin-top: 0; overflow-x: auto; flex: 1; }
    .workspace-disk { min-width: 9rem; flex: 1; }
  }
</style>
