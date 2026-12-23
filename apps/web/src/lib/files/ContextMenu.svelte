<script module lang="ts">
  export type MenuAnchor = {
    anchor: HTMLElement;
    point?: { x: number; y: number };
  };
</script>

<script lang="ts">
  import { onMount, type Snippet } from 'svelte';

  let { target, label, onDismiss, children }: {
    target: MenuAnchor;
    label: string;
    onDismiss: () => void;
    children: Snippet<[() => void]>;
  } = $props();

  let menu: HTMLDivElement;

  onMount(() => {
    target.anchor.focus({ preventScroll: true });
    menu.showPopover();
    const anchor = target.anchor.getBoundingClientRect();
    const point = target.point ?? { x: anchor.left, y: anchor.bottom + 4 };
    menu.style.left = `${Math.max(4, Math.min(point.x, document.documentElement.clientWidth - menu.offsetWidth - 4))}px`;
    menu.style.top = `${Math.max(4, Math.min(point.y, window.innerHeight - menu.offsetHeight - 4))}px`;
    menu.querySelector<HTMLButtonElement>('button:not(:disabled)')?.focus({ preventScroll: true });
  });

  function close() {
    menu.hidePopover();
  }

  function navigate(event: KeyboardEvent) {
    if (event.key === 'Escape' || event.key === 'Tab') {
      if (event.key === 'Escape') event.preventDefault();
      close();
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

<div class="context-menu" popover="auto" bind:this={menu} role="menu" tabindex="-1" aria-label={label}
  onkeydown={navigate} ontoggle={(event) => { if (event.newState === 'closed') onDismiss(); }}>
  {@render children(close)}
</div>

<style>
  .context-menu {
    position: fixed;
    inset: auto;
    min-width: 9.5rem;
    max-height: calc(100dvh - 8px);
    box-sizing: border-box;
    overflow: auto;
    margin: 0;
    padding: .3rem;
    border: 1px solid var(--drive-border);
    border-radius: .55rem;
    background: var(--drive-panel);
    color: var(--drive-text);
    box-shadow: 0 .5rem 1.65rem var(--drive-shadow);
  }
  .context-menu :global(:where([role="menuitem"])) {
    display: flex;
    align-items: center;
    gap: .5rem;
    width: 100%;
    min-height: 2rem;
    padding: .25rem .55rem;
    border: 0;
    border-radius: .35rem;
    background: transparent;
    color: inherit;
    text-align: start;
  }
  .context-menu :global(:where([role="menuitem"]:hover:enabled, [role="menuitem"]:focus-visible)) {
    background: var(--drive-hover);
  }
</style>
