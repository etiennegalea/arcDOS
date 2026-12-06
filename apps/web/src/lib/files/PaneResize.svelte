<script lang="ts">
  let { panel, width, minimum, maximum, onResize, onCommit }: {
    panel: 'sidebar' | 'preview' | 'map-sidebar';
    width: number;
    minimum: number;
    maximum: number;
    onResize: (width: number) => void;
    onCommit?: (width: number) => void;
  } = $props();

  const direction = $derived(panel === 'sidebar' ? 1 : -1);
  let drag: { pointerId: number; x: number; width: number; lastWidth?: number } | undefined;

  function bounded(next: number) {
    return Math.min(maximum, Math.max(minimum, next));
  }

  function begin(event: PointerEvent & { currentTarget: HTMLDivElement }) {
    if (event.button !== 0 || drag) return;
    event.preventDefault();
    event.currentTarget.focus();
    event.currentTarget.setPointerCapture(event.pointerId);
    drag = { pointerId: event.pointerId, x: event.clientX, width };
  }

  function move(event: PointerEvent) {
    if (drag?.pointerId !== event.pointerId) return;
    drag.lastWidth = bounded(drag.width + direction * (event.clientX - drag.x));
    onResize(drag.lastWidth);
  }

  function end(event: PointerEvent) {
    if (drag?.pointerId !== event.pointerId) return;
    const lastWidth = drag.lastWidth;
    drag = undefined;
    if (lastWidth !== undefined) onCommit?.(lastWidth);
  }

  function resizeByKey(event: KeyboardEvent) {
    let next: number;
    switch (event.key) {
      case 'ArrowLeft': next = width - direction * 16; break;
      case 'ArrowRight': next = width + direction * 16; break;
      case 'Home': next = minimum; break;
      case 'End': next = maximum; break;
      default: return;
    }
    event.preventDefault();
    const size = bounded(next);
    onResize(size);
    onCommit?.(size);
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions (A movable separator is a keyboard-focusable window splitter.) -->
<div role="separator" tabindex="0" aria-label={panel === 'map-sidebar' ? 'Resize map sidebar' : `Resize ${panel}`} aria-controls={`drive-${panel}`}
  aria-orientation="vertical" aria-valuemin={minimum} aria-valuemax={maximum} aria-valuenow={width}
  class:sidebar={panel === 'sidebar'} class:preview={panel === 'preview'} class:map-sidebar={panel === 'map-sidebar'}
  onpointerdown={begin} onpointermove={move} onlostpointercapture={end} onkeydown={resizeByKey}></div>

<style>
  div {
    position: absolute;
    z-index: 5;
    inset-block: 0;
    width: 0.6rem;
    cursor: col-resize;
    touch-action: none;
  }
  .sidebar { left: var(--drive-sidebar-track); transform: translateX(-50%); }
  .preview { right: var(--drive-preview-track); transform: translateX(50%); }
  .map-sidebar { right: var(--map-sidebar-track); transform: translateX(50%); }
  div::before {
    position: absolute;
    inset: 0 calc(50% - 1px);
    content: '';
  }
  div:is(:hover, :focus-visible, :active)::before { background: var(--drive-accent); }
  div:focus-visible { outline: none; }
  @media (max-width: 630px) { div { display: none; } }
  @media (max-width: 660px) { .map-sidebar { display: none; } }
</style>
