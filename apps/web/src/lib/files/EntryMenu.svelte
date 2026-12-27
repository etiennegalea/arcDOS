<script module lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { MenuAnchor } from './ContextMenu.svelte';

  export type EntryAction = 'info' | 'favorite' | 'rename' | 'trash' | 'delete-permanently' | 'cut' | 'copy' | 'hide' | 'unhide' | 'indexing' | 'face-matching';
  export type EntryMenuTarget = MenuAnchor & { entry: Entry };
  export type CanvasMenuTarget = MenuAnchor & { entry?: never };
</script>

<script lang="ts">
  import ContextMenu from './ContextMenu.svelte';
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

  const entries = $derived(selection ?? (target.entry ? [target.entry] : []));
  const openEntries = $derived(entries.filter((entry) => !entry.hidden && !entry.trashed));
  const hiddenEntries = $derived(entries.filter((entry) => entry.hidden && !entry.trashed));
  const canCopy = $derived(entries.some((entry) => !entry.trashed && entry.kind === EntryKind.FILE));

  function choose(close: () => void, action: EntryAction, entry = target.entry, items?: Entry[]) {
    close();
    if (entry) onAction(action, entry, items);
  }

  function create(close: () => void, kind: 'create-folder' | 'create-file') {
    close();
    onCreate?.(kind);
  }
</script>

{#snippet processingOptions(close: () => void, entry: Entry)}
  <button type="button" role="menuitem" tabindex="-1"
    disabled={!allowChanges || entry.indexingDisabledByParent}
    title="Folder settings apply to all contents. Existing results are kept."
    onclick={() => choose(close, 'indexing', entry)}><Icon name="search" size={16} />
    {entry.indexingDisabledByParent ? 'Indexing disabled by parent folder' : entry.indexingDisabled ? 'Enable indexing' : 'Disable indexing'}
  </button>
  <button type="button" role="menuitem" tabindex="-1"
    disabled={!allowChanges || entry.faceMatchingDisabledByParent}
    title="Folder settings apply to all contents. Existing faces are kept."
    onclick={() => choose(close, 'face-matching', entry)}><Icon name="sparkles" size={16} />
    {entry.faceMatchingDisabledByParent ? 'Face matching disabled by parent folder' : entry.faceMatchingDisabled ? 'Enable face matching' : 'Disable face matching'}
  </button>
{/snippet}

<ContextMenu {target} label={target.entry ? `Actions for ${target.entry.name}` : 'Folder actions'} {onDismiss}>
  {#snippet children(close)}
    {#if target.entry}
      <button type="button" role="menuitem" tabindex="-1" onclick={() => choose(close, 'info')}><Icon name="info" size={16} /> Info</button>
      {#if favorite !== undefined && !target.entry.trashed}
        <button type="button" role="menuitem" tabindex="-1" onclick={() => choose(close, 'favorite')}>
          <Icon name="star" size={16} filled={favorite} />{favorite ? 'Remove from favorites' : 'Add to favorites'}
        </button>
      {/if}
      <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges || target.entry.trashed}
        onclick={() => choose(close, 'rename')}><Icon name="rename" size={16} /> Rename</button>
      {#if !target.entry.trashed}
        <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
          onclick={() => choose(close, 'cut', target.entry, entries)}><Icon name="scissors" size={16} /> Cut</button>
        <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges || !canCopy}
          onclick={() => choose(close, 'copy', target.entry, entries)}><Icon name="copy" size={16} /> Copy</button>
      {/if}
      {#if allowVisibilityChanges && !target.entry.trashed}
        {#each [{ label: 'Hide', action: 'hide', icon: 'lock', items: openEntries },
          { label: 'Unhide', action: 'unhide', icon: 'unlock', items: hiddenEntries }] as { label, action, icon, items } (action)}
          {#if items.length}
            <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
              onclick={() => choose(close, action as EntryAction, target.entry, items)}>
              <Icon name={icon} size={16} />{label}{entries.length > 1 ? ` ${items.length} ${items.length === 1 ? 'item' : 'items'}` : ''}
            </button>
          {/if}
        {/each}
      {/if}
      {#if !target.entry.trashed}{@render processingOptions(close, target.entry)}{/if}
      {#if target.entry.trashed}
        <button type="button" role="menuitem" tabindex="-1" class="delete" disabled={!allowChanges}
          onclick={() => choose(close, 'delete-permanently', target.entry, entries)}><Icon name="trash" size={16} /> Delete permanently</button>
      {:else}
        <button type="button" role="menuitem" tabindex="-1" class="delete" disabled={!allowChanges}
          onclick={() => choose(close, 'trash')}><Icon name="trash" size={16} /> Delete</button>
      {/if}
    {:else}
      <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
        onclick={() => create(close, 'create-folder')}><Icon name="folder-plus" size={16} /> New folder</button>
      <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
        onclick={() => create(close, 'create-file')}><Icon name="file" size={16} /> Create file</button>
      {#if onPaste}
        <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges || !canPaste}
          onclick={() => { close(); onPaste?.(); }}><Icon name="clipboard" size={16} /> Paste</button>
      {/if}
      {#if directoryToHide}
        <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges}
          onclick={() => choose(close, 'hide', directoryToHide)}><Icon name="lock" size={16} /> Make hidden</button>
      {/if}
      {#if directoryToConfigure && !directoryToConfigure.trashed}{@render processingOptions(close, directoryToConfigure)}{/if}
    {/if}
  {/snippet}
</ContextMenu>

<style>
  .delete { color: var(--drive-error); }
</style>
