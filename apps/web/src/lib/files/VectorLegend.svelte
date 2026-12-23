<script lang="ts">
  import { colorGroup, colorLabel, groupColor, type ColorMode, type Point } from './vector-map';

  let { points, lightCanvas, mode = 'extension', toggleable = false, onHover }: { points: Point[]; lightCanvas: boolean; mode?: ColorMode; toggleable?: boolean; onHover: (group?: string) => void } = $props();
  const listId = $props.id();
  const rowHeight = 25;
  const overscan = 3;
  let expanded = $state(true);
  let list = $state<HTMLUListElement>();
  let height = $state(0);
  let scrollTop = $state(0);
  const legend = $derived.by(() => {
    // This temporary map only aggregates counts within a single derivation.
    // eslint-disable-next-line svelte/prefer-svelte-reactivity
    const counts = new Map<string, number>();
    for (const { file } of points) {
      const group = colorGroup(file, mode);
      counts.set(group, (counts.get(group) ?? 0) + 1);
    }
    return [...counts].sort(([a, first], [b, second]) => second - first || a.localeCompare(b));
  });
  const first = $derived(Math.min(legend.length, Math.max(0, Math.floor(scrollTop / rowHeight) - overscan)));
  const end = $derived(Math.min(legend.length, first + Math.ceil(height / rowHeight) + 2 * overscan));

  $effect(() => {
    void points;
    void mode;
    void expanded;
    if (list) list.scrollTop = 0;
    scrollTop = 0;
    return () => onHover();
  });
</script>

{#if points.length}
  <div class="legend">
    {#if toggleable}
      <button type="button" aria-expanded={expanded} aria-controls={listId}
        onclick={() => { expanded = !expanded; }}>{expanded ? 'Hide legend' : 'Show legend'}</button>
    {/if}
    <ul id={listId} aria-label="Color legend" hidden={!expanded} bind:this={list} bind:clientHeight={height}
      style:--legend-row-height={`${rowHeight}px`} onscroll={(event) => { onHover(); scrollTop = event.currentTarget.scrollTop; }}>
      {#if expanded}
        {#if first}<li class="spacer" aria-hidden="true" style:height={`${first * rowHeight}px`}></li>{/if}
        {#each legend.slice(first, end) as [group], index (group)}
          {@const label = colorLabel(group, mode)}
          <li onpointerenter={() => onHover(group)} onpointerleave={() => onHover()}
            aria-posinset={first + index + 1} aria-setsize={legend.length}>
            <span class="swatch" aria-hidden="true" style:--swatch={groupColor(group, mode, lightCanvas)}></span>
            <span class="label" title={label}>{label}</span>
          </li>
        {/each}
        {#if end < legend.length}<li class="spacer" aria-hidden="true" style:height={`${(legend.length - end) * rowHeight}px`}></li>{/if}
      {/if}
    </ul>
  </div>
{/if}

<style>
  .legend {
    position: absolute;
    inset: auto auto 0.75rem 0.75rem;
    display: flex;
    flex-direction: column-reverse;
    align-items: flex-start;
    gap: 0.25rem;
    width: max-content;
    max-width: calc(100% - 1.5rem);
    max-height: min(14rem, 45%);
    color: var(--plot-text, #d3dded);
    font-size: 0.8125rem;
    pointer-events: none;
  }
  ul, button {
    box-sizing: border-box;
    max-width: 100%;
    margin: 0;
    border: 1px solid var(--plot-border, #53617b77);
    border-radius: 0.35rem;
    background: var(--plot-overlay, #101a2cf5);
    pointer-events: auto;
  }
  button { flex: none; min-height: 1.75rem; padding: 0.15rem 0.5rem; color: inherit; font: inherit; cursor: pointer; }
  button:hover { background: var(--plot-hover, #263650); }
  button:focus-visible { outline: 2px solid var(--plot-focus, #b5cfff); outline-offset: 1px; }
  ul { min-height: 0; padding: 0 0.25rem; border: 0; background: transparent; color: var(--plot-text, white); text-shadow: var(--legend-shadow, 0 1px 3px #000); overflow: auto; overscroll-behavior: contain; list-style: none; }
  li { width: max-content; min-width: 100%; display: flex; box-sizing: border-box; height: var(--legend-row-height); align-items: center; gap: 0.4rem; }
  li:hover { background: var(--plot-overlay, #101a2cea); border-radius: 0.25rem; }
  li:hover .swatch { outline: 1px solid currentColor; outline-offset: 2px; }
  .label { white-space: nowrap; }
  .swatch { flex: none; width: 0.625rem; height: 0.625rem; border-radius: 50%; background: var(--swatch); }
  @container (max-width: 440px) {
    .legend { padding: .3rem .6rem; background: var(--plot-overlay, #101a2cf5); border-radius: .55rem; font-size: .75rem; }
  }
</style>
