<script lang="ts">
  import { onMount, type Snippet } from 'svelte';
  import Icon from './Icon.svelte';

  const defaultId = $props.id();
  let { label, id = defaultId, icon = 'filter', showTrigger = true, active = false, compact = $bindable(false), children }: {
    label: string;
    id?: string;
    icon?: string;
    showTrigger?: boolean;
    active?: boolean;
    compact?: boolean;
    children: Snippet;
  } = $props();
  let panel: HTMLElement;

  onMount(() => {
    const narrow = matchMedia('(max-width: 630px)');
    const update = () => { compact = narrow.matches; };
    update();
    narrow.addEventListener('change', update);
    return () => narrow.removeEventListener('change', update);
  });

  export function show() {
    if (compact && !panel.matches(':popover-open')) panel.showPopover();
  }
</script>

{#if showTrigger}
  <button class="trigger" class:active type="button" aria-label={label} title={label}
    aria-describedby={active ? `${id}-active` : undefined} popovertarget={id}>
    <Icon name={icon} size={19} />
    {#if active}<span id={`${id}-active`} class="drive-sr-only">Filters applied</span>{/if}
  </button>
{/if}
<section class="options" id={id} aria-label={label} popover={compact ? 'auto' : undefined} bind:this={panel}>
  <header>
    <strong>{label}</strong>
    <button type="button" aria-label={`Close ${label.toLowerCase()}`} popovertarget={id} popovertargetaction="hide">
      <Icon name="close" size={18} />
    </button>
  </header>
  {@render children()}
</section>

<style>
  .options { display: contents; }
  .trigger, header { display: none; }

  @media (max-width: 630px) {
    .trigger, header button {
      display: inline-grid;
      flex: none;
      width: 2.5rem;
      height: 2.5rem;
      place-items: center;
      padding: 0;
      border: 1px solid var(--drive-border);
      border-radius: 0.48rem;
      background: var(--drive-surface);
      color: var(--drive-text);
    }
    :is(.trigger, header button):hover { background: var(--drive-hover); }
    .trigger.active { border-color: var(--drive-accent); background: var(--drive-selected); }
    .options { display: none; }
    .options:popover-open {
      box-sizing: border-box;
      display: grid;
      gap: 0.65rem;
      inset: calc(3.5rem + env(safe-area-inset-top)) 0.75rem auto auto;
      width: min(24rem, calc(100vw - 1.5rem));
      max-height: min(70dvh, 30rem);
      margin: 0;
      padding: 0.8rem;
      overflow: auto;
      overscroll-behavior: contain;
      border: 1px solid var(--drive-border);
      border-radius: 0.75rem;
      background: var(--drive-panel);
      color: var(--drive-text);
      box-shadow: 0 0.75rem 2.5rem var(--drive-shadow);
    }
    header { display: flex; align-items: center; justify-content: space-between; gap: 0.75rem; }
  }
</style>
