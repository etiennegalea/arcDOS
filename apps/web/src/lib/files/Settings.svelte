<script lang="ts">
  import { onMount } from 'svelte';
  import { fileError, rpcOptions, type FileClient } from './client';
  import type { GifPlayback } from './thumbnail-frame';

  let { client, vaultEnabled, gifPlayback, onGifPlayback, onVaultChange, onClose }: {
    client: FileClient;
    vaultEnabled?: boolean;
    gifPlayback: GifPlayback;
    onGifPlayback: (value: GifPlayback) => void;
    onVaultChange: () => void;
    onClose: () => void;
  } = $props();

  let dialog: HTMLDialogElement;
  let theme = $state('system');
  let current = $state('');
  let replacement = $state('');
  let confirm = $state('');
  let busy = $state(false);
  let error = $state('');
  let saved = $state(false);
  const titleId = $props.id();

  onMount(() => {
    theme = document.documentElement.dataset.theme ?? 'system';
    const modal = dialog;
    modal.showModal();
    return () => modal.close();
  });

  function changeTheme(value: string) {
    theme = value;
    const root = document.documentElement;
    if (value === 'system') delete root.dataset.theme;
    else root.dataset.theme = value;
    try {
      if (value === 'system') localStorage.removeItem('arcdos.theme');
      else localStorage.setItem('arcdos.theme', value);
    } catch { /* The preference still applies to the current page. */ }
  }

  async function savePassword(event: SubmitEvent) {
    event.preventDefault();
    error = '';
    saved = false;
    if (replacement !== confirm) {
      error = 'The new passwords do not match.';
      return;
    }
    busy = true;
    try {
      await client.workspaces.changeVaultPassword({ currentPassword: current, newPassword: replacement }, rpcOptions());
      replacement = confirm = '';
      saved = true;
      onVaultChange();
    } catch (failure) {
      error = fileError(failure);
    } finally {
      current = '';
      busy = false;
    }
  }
</script>

<dialog class="drive-dialog settings" bind:this={dialog} aria-labelledby={titleId}
  oncancel={(event) => { event.preventDefault(); if (!busy) onClose(); }}>
  <h2 id={titleId}>Settings</h2>
  <div class="preferences">
    <label>Appearance
      <select value={theme} onchange={(event) => changeTheme(event.currentTarget.value)}>
        <option value="system">System</option>
        <option value="light">Light</option>
        <option value="dark">Dark</option>
      </select>
    </label>
    <label>GIF autoplay
      <select value={gifPlayback} onchange={(event) => onGifPlayback(event.currentTarget.value as GifPlayback)}>
        <option value="always">Always</option>
        <option value="hover">On hover only</option>
        <option value="off">Off</option>
      </select>
    </label>
  </div>
  {#if vaultEnabled}
    <form onsubmit={savePassword}>
      <h3>Vault password</h3>
      <p>Changing the password locks the vault on every device.</p>
      <label>Current password
        <input type="password" bind:value={current} autocomplete="current-password" maxlength="256" required disabled={busy} />
      </label>
      <label>New password
        <input type="password" bind:value={replacement} autocomplete="new-password" minlength="12" maxlength="256" required disabled={busy} />
      </label>
      <label>Repeat new password
        <input type="password" bind:value={confirm} autocomplete="new-password" minlength="12" maxlength="256" required disabled={busy} />
      </label>
      {#if error}<p class="drive-gate-error" role="alert">{error}</p>{/if}
      {#if saved}<p role="status">Vault password changed.</p>{/if}
      <button type="submit" class="drive-primary" disabled={busy}>{busy ? 'Saving…' : 'Change vault password'}</button>
    </form>
  {:else if vaultEnabled === false}
    <p>The vault can be enabled in the server configuration.</p>
  {/if}
  <div class="drive-dialog-actions"><button type="button" disabled={busy} onclick={onClose}>Done</button></div>
</dialog>

<style>
  .settings { max-height: calc(100dvh - 2rem); overflow: auto; }
  .preferences { display: grid; gap: .75rem; }
  .settings label { display: grid; gap: .3rem; }
  .settings select {
    min-height: 2.4rem;
    padding: .35rem .55rem;
    border: 1px solid var(--drive-border);
    border-radius: .45rem;
    color: var(--drive-text);
    background: var(--drive-surface);
    font: inherit;
  }
  .settings form { margin-top: 1rem; padding-top: 1rem; border-top: 1px solid var(--drive-border); }
  h3 { margin: 0; font-size: 1rem; }
</style>
