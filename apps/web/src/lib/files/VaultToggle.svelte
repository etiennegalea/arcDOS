<script lang="ts">
  import { onDestroy } from 'svelte';
  import { fileError, rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';

  let { client, unlocked, onChange, onError }: {
    client: FileClient;
    unlocked: boolean;
    onChange: (unlocked: boolean) => void;
    onError: (message: string) => void;
  } = $props();

  let showUnlock = $state(false);
  let password = $state('');
  let busy = $state(false);
  let error = $state('');
  let dialog = $state<HTMLDialogElement>();
  let activeRequest: AbortController | undefined;

  $effect(() => {
    if (showUnlock && dialog && !dialog.open) dialog.showModal();
    else if (!showUnlock && dialog?.open) dialog.close();
  });

  function closeUnlock() {
    showUnlock = false;
    password = '';
  }

  async function unlock(event: SubmitEvent) {
    event.preventDefault();
    if (busy) return;
    busy = true;
    error = '';
    const api = client.workspaces;
    const request = new AbortController();
    activeRequest = request;
    try {
      const options = rpcOptions(request.signal);
      await api.unlockWorkspace({ password, browserSession: true }, options);
      const status = await api.listWorkspaces({}, options);
      if (request.signal.aborted) return;
      if (!status.vaultUnlocked) throw new Error('The browser could not establish the vault session.');
      closeUnlock();
      onChange(true);
    } catch (failure) {
      if (!request.signal.aborted) error = fileError(failure);
    } finally {
      password = '';
      busy = false;
    }
  }

  async function lock() {
    if (busy) return;
    busy = true;
    const request = new AbortController();
    activeRequest = request;
    try {
      await client.workspaces.lockWorkspace({}, rpcOptions(request.signal));
      if (!request.signal.aborted) onChange(false);
    } catch (failure) {
      if (!request.signal.aborted) onError(fileError(failure));
    } finally {
      busy = false;
    }
  }

  onDestroy(() => activeRequest?.abort());
</script>

<button class="drive-search-launch vault-toggle" type="button" aria-label="Vault" aria-pressed={unlocked}
  aria-haspopup={unlocked ? undefined : 'dialog'} title={unlocked ? 'Lock vault' : 'Unlock vault'} disabled={busy}
  onclick={() => { error = ''; if (unlocked) void lock(); else showUnlock = true; }}>
  <Icon name={unlocked ? 'unlock' : 'lock'} size={18} />
</button>

<dialog class="drive-dialog vault-unlock" bind:this={dialog} aria-labelledby="vault-unlock-title"
  oncancel={(event) => { event.preventDefault(); if (!busy) closeUnlock(); }}>
  <form onsubmit={unlock}>
    <h2 id="vault-unlock-title">Unlock vault</h2>
    <p>Enter the vault password to see and manage hidden files and folders. The vault stays unlocked until you lock it or sign out.</p>
    <label for="vault-password">Vault password</label>
    <input id="vault-password" type="password" bind:value={password} autocomplete="current-password" maxlength="256" required disabled={busy} />
    {#if error}<p class="drive-gate-error" role="alert">{error}</p>{/if}
    <div class="drive-dialog-actions">
      <button type="button" disabled={busy} onclick={closeUnlock}>Cancel</button>
      <button class="drive-primary" type="submit" disabled={busy || !password}>{busy ? 'Unlocking…' : 'Unlock'}</button>
    </div>
  </form>
</dialog>

<style>
  button.vault-toggle {
    border-color: var(--drive-vault-border);
    background: var(--drive-vault-locked);
    color: var(--drive-vault-text);
  }
  .vault-toggle[aria-pressed='true'] { background: var(--drive-vault-unlocked); }
  .vault-toggle:hover { border-color: var(--drive-vault-accent); }
  .vault-toggle:focus-visible { outline-color: var(--drive-vault-accent); }
  .vault-unlock {
    --drive-accent: var(--drive-vault-accent);
    --drive-primary-bg: light-dark(#572674, #653878);
    --drive-primary-hover: light-dark(#74378d, #884989);
    background: var(--drive-vault-locked);
  }
</style>
