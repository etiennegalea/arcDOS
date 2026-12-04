<script module lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';

  export type EntryAction = 'preview' | 'rename' | 'trash';
  export type EntryMenuTarget = {
    entry: Entry;
    anchor: HTMLButtonElement;
    point?: { x: number; y: number };
  };
</script>

<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';

  let { target, allowChanges, onAction, onDismiss }: {
    target: EntryMenuTarget;
    allowChanges: boolean;
    onAction: (action: EntryAction, entry: Entry) => void;
    onDismiss: () => void;
  } = $props();

  let menu: HTMLDivElement;

  onMount(() => {
    target.anchor.focus({ preventScroll: true });
    menu.showPopover();
    const anchor = target.anchor.getBoundingClientRect();
    const point = target.point ?? { x: anchor.left, y: anchor.bottom + 4 };
    menu.style.left = `${Math.max(4, Math.min(point.x, document.documentElement.clientWidth - menu.offsetWidth - 4))}px`;
    menu.style.top = `${Math.max(4, Math.min(point.y, window.innerHeight - menu.offsetHeight - 4))}px`;
    menu.querySelector('button')?.focus({ preventScroll: true });
  });

  function choose(action: EntryAction) {
    menu.hidePopover();
    onAction(action, target.entry);
  }

  function navigate(event: KeyboardEvent) {
    if (event.key === 'Escape' || event.key === 'Tab') {
      if (event.key === 'Escape') event.preventDefault();
      menu.hidePopover();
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

<div class="entry-menu" popover="auto" bind:this={menu} role="menu" tabindex="-1" aria-label={`Actions for ${target.entry.name}`}
  onkeydown={navigate} ontoggle={(event) => { if (event.newState === 'closed') onDismiss(); }}>
  <button type="button" role="menuitem" tabindex="-1" onclick={() => choose('preview')}><Icon name="eye" size={16} /> Preview</button>
  <button type="button" role="menuitem" tabindex="-1" disabled={!allowChanges || target.entry.trashed}
    onclick={() => choose('rename')}><Icon name="rename" size={16} /> Rename</button>
  <button type="button" role="menuitem" tabindex="-1" class="delete" disabled={!allowChanges || target.entry.trashed}
    onclick={() => choose('trash')}><Icon name="trash" size={16} /> Delete</button>
</div>

<style>
  .entry-menu {
    position: fixed;
    inset: auto;
    min-width: 9.5rem;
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
