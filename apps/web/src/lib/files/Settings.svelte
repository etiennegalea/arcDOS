<script lang="ts">
  import { onMount } from 'svelte';
  import { fileError, rpcOptions, type FileClient } from './client';
  import type { GifPlayback } from './thumbnail-frame';

  let {
    client, vaultEnabled, gifPlayback, onGifPlayback, videoHoverPreview, onVideoHoverPreview,
    openWithOneClick, onOpenWithOneClick, onVaultChange, onClose
  }: {
    client: FileClient;
    vaultEnabled?: boolean;
    gifPlayback: GifPlayback;
    onGifPlayback: (value: GifPlayback) => void;
    videoHoverPreview: boolean;
    onVideoHoverPreview: (value: boolean) => void;
    openWithOneClick: boolean;
    onOpenWithOneClick: (value: boolean) => void;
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
  const tabs = ['General', 'Privacy'] as const;
  type Tab = typeof tabs[number];
  let activeTab = $state<Tab>('General');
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

  function navigateTabs(event: KeyboardEvent) {
    let target: Tab;
    switch (event.key) {
      case 'ArrowLeft':
      case 'ArrowRight': target = activeTab === 'General' ? 'Privacy' : 'General'; break;
      case 'Home': target = 'General'; break;
      case 'End': target = 'Privacy'; break;
      default: return;
    }
    event.preventDefault();
    activeTab = target;
    dialog.querySelector<HTMLButtonElement>(`[id="${titleId}-${target}-tab"]`)?.focus();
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

{#snippet slider(label: string, checked: boolean, change: (value: boolean) => void, description?: string, accessibleName = label)}
  <button type="button" class="setting-switch" role="switch" aria-label={accessibleName} aria-checked={checked}
    onclick={() => change(!checked)}>
    <span>{label}{#if description}<small aria-hidden="true">{description}</small>{/if}</span>
    <span class="switch-track" aria-hidden="true"></span>
  </button>
{/snippet}

<dialog class="drive-dialog settings" bind:this={dialog} aria-labelledby={titleId}
  oncancel={(event) => { event.preventDefault(); if (!busy) onClose(); }}>
  <h2 id={titleId}>Settings</h2>
  <div class="settings-tabs" role="tablist" aria-label="Settings sections">
    {#each tabs as tab (tab)}
      <button type="button" role="tab" id={`${titleId}-${tab}-tab`}
        aria-selected={activeTab === tab} aria-controls={`${titleId}-${tab}-panel`}
        tabindex={activeTab === tab ? 0 : -1} onkeydown={navigateTabs} onclick={() => { activeTab = tab; }}>{tab}</button>
    {/each}
  </div>
  <div id={`${titleId}-General-panel`} role="tabpanel" aria-labelledby={`${titleId}-General-tab`} hidden={activeTab !== 'General'}>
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
      {@render slider('Play video previews on hover', videoHoverPreview, onVideoHoverPreview)}
      {@render slider('Open files and folders', openWithOneClick, onOpenWithOneClick, openWithOneClick ? 'One click' : 'Double-click', 'Open files and folders with one click')}
    </div>
  </div>
  <div id={`${titleId}-Privacy-panel`} role="tabpanel" aria-labelledby={`${titleId}-Privacy-tab`} hidden={activeTab !== 'Privacy'}>
    {#if vaultEnabled}
      <form onsubmit={savePassword}>
        <h3>Vault password</h3>
        <p>Use at least 8 characters. Changing the password locks the vault on every device.</p>
        <label>Current password
          <input type="password" bind:value={current} autocomplete="current-password" maxlength="256" required disabled={busy} />
        </label>
        <label>New password
          <input type="password" bind:value={replacement} autocomplete="new-password" minlength="8" maxlength="256" required disabled={busy} />
        </label>
        <label>Repeat new password
          <input type="password" bind:value={confirm} autocomplete="new-password" minlength="8" maxlength="256" required disabled={busy} />
        </label>
        {#if error}<p class="drive-gate-error" role="alert">{error}</p>{/if}
        {#if saved}<p role="status">Vault password changed.</p>{/if}
        <button type="submit" class="drive-primary" disabled={busy}>{busy ? 'Saving…' : 'Change vault password'}</button>
      </form>
    {:else if vaultEnabled === false}
      <p>The vault can be enabled in the server configuration.</p>
    {/if}
  </div>
  <div class="drive-dialog-actions"><button type="button" disabled={busy} onclick={onClose}>Done</button></div>
</dialog>

<style>
  .settings { max-height: calc(100dvh - 2rem); overflow: auto; }
  .preferences { display: grid; gap: .75rem; }
  .settings label { display: grid; gap: .3rem; }
  .settings-tabs { display: flex; gap: .35rem; margin-bottom: .85rem; border-bottom: 1px solid var(--drive-border); }
  .settings-tabs button {
    padding: .45rem .65rem;
    border: 0;
    border-bottom: 2px solid transparent;
    background: transparent;
    color: var(--drive-muted);
    font: inherit;
    cursor: pointer;
  }
  .settings-tabs button[aria-selected='true'] { border-bottom-color: var(--drive-accent); color: var(--drive-text); }
  .settings select {
    min-height: 2.4rem;
    padding: .35rem .55rem;
    border: 1px solid var(--drive-border);
    border-radius: .45rem;
    color: var(--drive-text);
    background: var(--drive-surface);
    font: inherit;
  }
  .setting-switch {
    display: flex;
    justify-content: space-between;
    align-items: center;
    gap: .6rem;
    min-height: 2.75rem;
    padding: .35rem 0;
    border: 0;
    border-radius: .45rem;
    color: var(--drive-text);
    background: transparent;
    font: inherit;
    text-align: start;
    cursor: pointer;
  }
  .setting-switch small { display: block; font-size: .82rem; color: var(--drive-muted); }
  .switch-track {
    position: relative;
    flex: none;
    width: 2.5rem;
    height: 1.4rem;
    border-radius: 1rem;
    background: var(--drive-muted);
  }
  .switch-track::before {
    position: absolute;
    inset: .175rem auto auto .175rem;
    width: 1.05rem;
    height: 1.05rem;
    border-radius: 50%;
    background: white;
    content: '';
    transition: left 150ms ease;
  }
  .setting-switch[aria-checked='true'] .switch-track { background: var(--drive-accent); }
  .setting-switch[aria-checked='true'] .switch-track::before { left: 1.275rem; }
  @media (prefers-reduced-motion: reduce) { .switch-track::before { transition: none; } }
  h3 { margin: 0; font-size: 1rem; }
</style>
