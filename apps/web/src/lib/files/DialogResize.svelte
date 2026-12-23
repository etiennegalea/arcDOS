<script lang="ts">
  let { label }: { label: string } = $props();
  let handle: HTMLButtonElement;
  let drag: { id: number; x: number; y: number; width: number; height: number } | undefined;

  function begin(event: PointerEvent) {
    if (event.button !== 0 || drag) return;
    const dialog = handle.closest('dialog')!;
    handle.setPointerCapture(event.pointerId);
    drag = { id: event.pointerId, x: event.clientX, y: event.clientY, width: dialog.offsetWidth, height: dialog.offsetHeight };
  }

  function resize(width: number, height: number) {
    const dialog = handle.closest('dialog')!;
    dialog.style.width = Math.min(window.innerWidth, Math.max(0, width)) + 'px';
    dialog.style.height = Math.min(window.innerHeight, Math.max(0, height)) + 'px';
  }

  function move(event: PointerEvent) {
    if (drag?.id !== event.pointerId) return;
    // Both edges move because the dialog stays centered.
    resize(drag.width + 2 * (event.clientX - drag.x), drag.height + 2 * (event.clientY - drag.y));
  }

  function reset() {
    const dialog = handle.closest('dialog')!;
    dialog.style.removeProperty('width');
    dialog.style.removeProperty('height');
  }

  function keydown(event: KeyboardEvent) {
    const x = Number(event.key === 'ArrowRight') - Number(event.key === 'ArrowLeft');
    const y = Number(event.key === 'ArrowDown') - Number(event.key === 'ArrowUp');
    if (!x && !y) return;
    event.preventDefault();
    const dialog = handle.closest('dialog')!;
    resize(dialog.offsetWidth + 24 * x, dialog.offsetHeight + 24 * y);
  }
</script>

<button bind:this={handle} type="button" aria-label={label}
  title="Drag or use arrow keys to resize. Double-click or press Enter to reset."
  onpointerdown={begin} onpointermove={move} onlostpointercapture={() => { drag = undefined; }}
  onkeydown={keydown} ondblclick={reset} onclick={(event) => { if (!event.detail) reset(); }}>
  <svg width="16" height="16" viewBox="0 0 16 16" aria-hidden="true">
    <path d="M2 13 13 2M8 13 13 8" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
  </svg>
</button>

<style>
  button {
    position: absolute;
    bottom: 0;
    right: 0;
    z-index: 2;
    display: grid;
    place-items: center;
    width: 1.5rem;
    height: 1.5rem;
    border: 0;
    padding: 0;
    background: transparent;
    color: var(--drive-muted);
    cursor: nwse-resize;
    touch-action: none;
    outline-offset: -4px;
  }
  button:hover, button:focus-visible { color: var(--drive-accent); }
</style>
