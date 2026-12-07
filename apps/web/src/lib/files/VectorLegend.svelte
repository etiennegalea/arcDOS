<script lang="ts">
  import { SvelteMap } from 'svelte/reactivity';
  import { colorGroup, colorLabel, groupColor, type ColorMode, type Point } from './vector-map';

  let { points, mode = 'extension' }: { points: Point[]; mode?: ColorMode } = $props();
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
  <ul aria-label="Color legend">
    {#each legend.slice(0, 8) as [group, count] (group)}
      <li><span class="swatch" style:--swatch={groupColor(group)}></span><span>{colorLabel(group, mode)}</span><small>{count.toLocaleString()}</small></li>
    {/each}
    {#if legend.length > 8}<li>+{legend.length - 8} more</li>{/if}
  </ul>
{/if}

<style>
  ul { position: absolute; inset: auto auto 0.75rem 0.75rem; display: flex; flex-wrap: wrap; align-items: center; gap: 0.18rem 0.65rem; max-width: calc(100% - 1.5rem); margin: 0; padding: 0.22rem 0.45rem; border-radius: 0.35rem; background: #101a2cec; color: #d3dded; font-size: 0.75rem; list-style: none; pointer-events: none; }
  li { display: flex; min-width: 0; align-items: center; gap: 0.28rem; }
  li span:nth-child(2) { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  small { color: #b6c4d9; }
  .swatch { flex: none; width: 0.66rem; height: 0.66rem; border: 1px solid #53617b77; border-radius: 50%; background: var(--swatch); }
</style>
