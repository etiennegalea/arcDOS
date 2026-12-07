<script lang="ts">
  import { SvelteMap } from 'svelte/reactivity';
  import { colorGroup, colorLabel, groupColor, type ColorMode, type Point } from './vector-map';

  let { points, mode = 'extension' }: { points: Point[]; mode?: ColorMode } = $props();
  const listId = $props.id();
  let expanded = $state(true);
  const legend = $derived.by(() => {
    const counts = new SvelteMap<string, number>();
    for (const { file } of points) {
      const group = colorGroup(file, mode);
      counts.set(group, (counts.get(group) ?? 0) + 1);
    }
    return [...counts].sort(([a, first], [b, second]) => second - first || a.localeCompare(b));
  });
</script>

{#if legend.length}
  <div class="legend">
    <button type="button" aria-expanded={expanded} aria-controls={listId}
      onclick={() => { expanded = !expanded; }}>{expanded ? 'Hide legend' : 'Show legend'}</button>
    <ul id={listId} aria-label="Color legend" hidden={!expanded}>
      {#if expanded}
        {#each legend as [group, count] (group)}
          {@const label = colorLabel(group, mode)}
          <li>
            <span class="swatch" aria-hidden="true" style:--swatch={groupColor(group)}></span>
            <span class="label" title={label}>{label}</span>
            <small>{count.toLocaleString()}</small>
          </li>
        {/each}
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
    max-width: min(14rem, calc(100% - 1.5rem));
    max-height: min(14rem, 45%);
    color: #d3dded;
    font-size: 0.75rem;
    pointer-events: none;
  }
  ul, button {
    box-sizing: border-box;
    max-width: 100%;
    margin: 0;
    border: 1px solid #53617b77;
    border-radius: 0.35rem;
    background: #101a2cf5;
    pointer-events: auto;
  }
  button { flex: none; min-height: 1.75rem; padding: 0.15rem 0.5rem; color: inherit; font: inherit; cursor: pointer; }
  button:hover { background: #263650; }
  button:focus-visible { outline: 2px solid #b5cfff; outline-offset: 1px; }
  ul { min-width: min(8rem, 100%); min-height: 0; padding: 0.25rem 0.45rem; overflow: auto; overscroll-behavior: contain; list-style: none; }
  li { display: flex; min-width: 0; align-items: center; gap: 0.4rem; padding: 0.14rem 0; }
  .label { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small { margin-inline-start: auto; color: #b6c4d9; font-variant-numeric: tabular-nums; }
  .swatch { flex: none; width: 0.66rem; height: 0.66rem; border: 1px solid #53617b77; border-radius: 50%; background: var(--swatch); }
</style>
