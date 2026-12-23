<script module lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';

  export type EntryAction = 'info' | 'favorite' | 'rename' | 'trash' | 'cut' | 'copy' | 'hide' | 'unhide' | 'indexing' | 'face-matching';
  type MenuAnchor = {
    anchor: HTMLElement;
    point?: { x: number; y: number };
  };
  export type EntryMenuTarget = MenuAnchor & { entry: Entry };
  export type CanvasMenuTarget = MenuAnchor & { entry?: never };
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import { EntryKind } from '../gen/arcdos/files/v1/files_pb';
  import Icon from './Icon.svelte';

  let { target, allowChanges, allowVisibilityChanges = false, selection, directoryToHide, directoryToConfigure,
    favorite, canPaste = false, onAction, onCreate, onPaste, onDismiss }: {
    target: EntryMenuTarget | CanvasMenuTarget;
    allowChanges: boolean;
    allowVisibilityChanges?: boolean;
    selection?: Entry[];
    directoryToHide?: Entry;
    directoryToConfigure?: Entry;
    favorite?: boolean;
    canPaste?: boolean;
    onAction: (action: EntryAction, entry: Entry, items?: Entry[]) => void;
    onCreate?: (kind: 'create-folder' | 'create-file') => void;
    onPaste?: () => void;
    onDismiss: () => void;
  } = $props();

  let menu: HTMLDivElement;
  const entries = $derived(selection ?? (target.entry ? [target.entry] : []));
  const openEntries = $derived(entries.filter((entry) => !entry.hidden && !entry.trashed));
  const hiddenEntries = $derived(entries.filter((entry) => entry.hidden && !entry.trashed));
  const canCopy = $derived(entries.some((entry) => !entry.trashed && entry.kind === EntryKind.FILE));

  onMount(() => {
    target.anchor.focus({ preventScroll: true });
    menu.showPopover();
    const anchor = target.anchor.getBoundingClientRect();
    const point = target.point ?? { x: anchor.left, y: anchor.bottom + 4 };
    menu.style.left = `${Math.max(4, Math.min(point.x, document.documentElement.clientWidth - menu.offsetWidth - 4))}px`;
    menu.style.top = `${Math.max(4, Math.min(point.y, window.innerHeight - menu.offsetHeight - 4))}px`;
    menu.querySelector('button')?.focus({ preventScroll: true });
  });

  function choose(action: EntryAction, entry = target.entry, items?: Entry[]) {
    menu.hidePopover();
    if (entry) onAction(action, entry, items);
  }

  function create(kind: 'create-folder' | 'create-file') {
    menu.hidePopover();
    onCreate?.(kind);
  }

  function paste() {
    menu.hidePopover();
    onPaste?.();
  }

  function navigate(event: KeyboardEvent) {
    if (event.key === 'Escape' || event.key === 'Tab') {
      if (event.key === 'Escape') event.preventDefault();
      menu.hidePopover();
      if (event.key === 'Escape') target.anchor.focus({ preventScroll: true });
      onDismiss();
      return;
    }
    const items = [...menu.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];
    const index = items.findIndex((item) => item === event.target);
    let next: number;
    switch (event.key) {
      case 'ArrowDown': next = (index + 1) % items.length; break;
      case 'ArrowUp': next = (index - 1 + items.length) % items.length; break;
      case 'Home': next = 0; break;
      case 'End': next = items.length - 1; break;
      default: return;
    }
    event.preventDefault();
    items[next]?.focus();
  }
</script>

{#snippet processingOptions(entry: Entry)}
  <button type="button" role="menuitem" tabindex="-1"
    disabled={!allowChanges || entry.indexingDisabledByParent}
    title="Folder settings apply to all contents. Existing results are kept."
    onclick={() => choose('indexing', entry)}><Icon name="search" size={16} />
    {entry.indexingDisabledByParent ? 'Indexing disabled by parent folder' : entry.indexingDisabled ? 'Enable indexing' : 'Disable indexing'}
  </button>
  <button type="button" role="menuitem" tabindex="-1"
    disabled={!allowChanges || entry.faceMatchingDisabledByParent}
    title="Folder settings apply to all contents. Existing faces are kept."
    onclick={() => choose('face-matching', entry)}><Icon name="sparkles" size={16} />
    {entry.faceMatchingDisabledByParent ? 'Face matching disabled by parent folder' : entry.faceMatchingDisabled ? 'Enable face matching' : 'Disable face matching'}
  </button>
{/snippet}

<div class="entry-menu" popover="auto" bind:this={menu} role="menu" tabindex="-1"
  aria-label={target.entry ? `Actions for ${target.entry.name}` : 'Folder actions'}
  onkeydown={navigate} ontoggle={(event) => { if (event.newState === 'closed') onDismiss(); }}>
  {#if target.entry}
    <button type="button" role="menuitem" tabindex="-1" onclick={() => choose('info')}><Icon name="info" size={16} /> Info</button>
    {#if favorite !== undefined && !target.entry.trashed}
      <button type="button" role="menuitem" tabindex="-1" onclick={() => choose('favorite')}>
        <Icon name="star" size={16} filled={favorite} />{favorite ? 'Remove from favorites' : 'Add to favorites'}
      </button>
    {/if}
    <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges || target.entry.trashed}
      onclick={() => choose('rename')}><Icon name="rename" size={16} /> Rename</button>
    {#if !target.entry.trashed}
      <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
        onclick={() => choose('cut', target.entry, entries)}><Icon name="scissors" size={16} /> Cut</button>
      <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges || !canCopy}
        onclick={() => choose('copy', target.entry, entries)}><Icon name="copy" size={16} /> Copy</button>
    {/if}
    {#if allowVisibilityChanges && !target.entry.trashed}
      {#each [{ label: 'Hide', action: 'hide', icon: 'lock', items: openEntries },
        { label: 'Unhide', action: 'unhide', icon: 'unlock', items: hiddenEntries }] as { label, action, icon, items } (action)}
        {#if items.length}
          <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
            onclick={() => choose(action as EntryAction, target.entry, items)}>
            <Icon name={icon} size={16} />{label}{entries.length > 1 ? ` ${items.length} ${items.length === 1 ? 'item' : 'items'}` : ''}
          </button>
        {/if}
      {/each}
    {/if}
    {#if !target.entry.trashed}{@render processingOptions(target.entry)}{/if}
    <button type="button" role="menuitem" tabindex="-1" class="delete" disabled={!allowChanges || target.entry.trashed}
      onclick={() => choose('trash')}><Icon name="trash" size={16} /> Delete</button>
  {:else}
    <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
      onclick={() => create('create-folder')}><Icon name="folder-plus" size={16} /> New folder</button>
    <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
      onclick={() => create('create-file')}><Icon name="file" size={16} /> Create file</button>
    {#if onPaste}
      <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges || !canPaste}
        onclick={paste}><Icon name="clipboard" size={16} /> Paste</button>
    {/if}
    {#if directoryToHide}
      <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
        onclick={() => choose('hide', directoryToHide)}><Icon name="lock" size={16} /> Make hidden</button>
    {/if}
    {#if directoryToConfigure && !directoryToConfigure.trashed}{@render processingOptions(directoryToConfigure)}{/if}
  {/if}
</div>

<style>
  .entry-menu {
    position: fixed;
    inset: auto;
    min-width: 9.5rem;
    max-height: calc(100dvh - 8px);
    box-sizing: border-box;
    overflow: auto;
    margin: 0;
    padding: 0.3rem;
    border: 1px solid var(--drive-border);
    border-radius: 0.55rem;
    background: var(--drive-panel);
    color: var(--drive-text);
    box-shadow: 0 0.5rem 1.65rem var(--drive-shadow);
  }
  button {
    display: flex;
    align-items: center;
    gap: 0.5rem;
    width: 100%;
    min-height: 2rem;
    padding: 0.25rem 0.55rem;
    border: 0;
    border-radius: 0.35rem;
    background: transparent;
    color: inherit;
    text-align: start;
  }
  button:hover:enabled, button:focus-visible { background: var(--drive-hover); }
  .delete { color: var(--drive-error); }
</style>
