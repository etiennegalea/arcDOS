<script lang="ts">
  import { onDestroy } from 'svelte';
  import { fileError, rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';

  let { client, onTokenChange }: {
    client: FileClient;
    onTokenChange: (token?: string) => void;
  } = $props();

  let token = $state('');
  let showUnlock = $state(false);
  let password = $state('');
  let busy = $state(false);
  let error = $state('');
  let dialog = $state<HTMLDialogElement>();
  let expiresAt = 0;
  let expiry: ReturnType<typeof setTimeout> | undefined;
  let unlockRequest: AbortController | undefined;
  let tokenApi: FileClient['workspaces'] | undefined;

  $effect(() => {
    if (showUnlock && dialog && !dialog.open) dialog.showModal();
    else if (!showUnlock && dialog?.open) dialog.close();
  });

  $effect(() => {
    function checkExpiry() {
      if (token && Date.now() >= expiresAt) lock();
    }
    document.addEventListener('visibilitychange', checkExpiry);
    return () => document.removeEventListener('visibilitychange', checkExpiry);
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
    unlockRequest = request;
    const started = Date.now();
    try {
      const result = await api.unlockWorkspace({ password }, rpcOptions(request.signal));
      if (request.signal.aborted) {
        if (result.sessionToken) void api.lockWorkspace({ sessionToken: result.sessionToken }, rpcOptions()).catch(() => undefined);
        return;
      }
      if (!result.sessionToken || !result.expiresInSeconds) throw new Error('The server returned an invalid unlock response.');
      token = result.sessionToken;
      tokenApi = api;
      expiresAt = started + result.expiresInSeconds * 1_000;
      expiry = setTimeout(lock, Math.max(0, expiresAt - Date.now()));
      closeUnlock();
      onTokenChange(token);
    } catch (failure) {
      if (!request.signal.aborted) error = fileError(failure);
    } finally {
      password = '';
      busy = false;
    }
  }

  export function lock() {
    clearTimeout(expiry);
    if (!token) return;
    const sessionToken = token;
    const api = tokenApi;
    token = '';
    tokenApi = undefined;
    onTokenChange();
    void api?.lockWorkspace({ sessionToken }, rpcOptions()).catch(() => undefined);
  }

  onDestroy(() => {
    unlockRequest?.abort();
    lock();
  });
</script>

<button class="drive-search-launch vault-toggle" type="button" aria-label="Vault" aria-pressed={Boolean(token)}
  aria-haspopup={token ? undefined : 'dialog'} title={token ? 'Lock vault' : 'Unlock vault'}
  onclick={() => { error = ''; if (token) lock(); else showUnlock = true; }}>
  <Icon name={token ? 'unlock' : 'lock'} size={18} />
</button>

<dialog class="drive-dialog vault-unlock" bind:this={dialog} aria-labelledby="vault-unlock-title"
  oncancel={(event) => { event.preventDefault(); if (!busy) closeUnlock(); }}>
  <form onsubmit={unlock}>
    <h2 id="vault-unlock-title">Unlock vault</h2>
    <p>Enter the vault password to see and manage hidden files and folders. The vault locks after 15 minutes.</p>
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
