<script lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { SearchHit, SearchLink } from '../gen/arcdos/search/v1/search_pb';
  import Icon from './Icon.svelte';
  import MobileOptions from './MobileOptions.svelte';
  import type { FileClient } from './client';
  import VectorLegend from './VectorLegend.svelte';
  import VectorPlot, { type PlotStatus } from './VectorPlot.svelte';
  import { colorModes, layoutFiles, type ColorMode, type Connection } from './vector-map';

  let { hits, links, activeId, thumbnailClient, onHover, onOpen }: {
    hits: SearchHit[];
    links: SearchLink[];
    activeId: string;
    thumbnailClient: FileClient;
    onHover: (id: string) => void;
    onOpen: (entry: Entry) => void;
  } = $props();
  let plot: ReturnType<typeof VectorPlot>;
  let plotStatus = $state<PlotStatus>('loading');
  let showConnections = $state(true);
  let autoRotate = $state(true);
  let colorMode = $state<ColorMode>('extension');

  const points = $derived(layoutFiles(hits.filter((hit) => hit.position && hit.entry)));
  const pointsById = $derived(new Map(points.map((point) => [point.id, point])));
  const activePoint = $derived(pointsById.get(activeId));
  const connections = $derived(links.flatMap(({ sourceId, targetId }): Connection[] => {
    const source = pointsById.get(sourceId);
    const target = pointsById.get(targetId);
    return source && target && source.space === target.space ? [[source, target]] : [];
  }));
  const activeNeighbors = $derived(activePoint ? connections.flatMap(([source, target]) =>
    source.id === activeId ? [target] : target.id === activeId ? [source] : []) : []);
  const ready = $derived(plotStatus === 'ready');

  function openPoint(id: string) {
    const entry = pointsById.get(id)?.file.entry;
    if (entry) onOpen(entry);
  }
</script>

<figure aria-label="Embedding graph">
  <figcaption>
    <strong>Related results</strong>
    <MobileOptions label="Graph options" icon="settings">
    <select aria-label="Color by" bind:value={colorMode}>
      {#each colorModes as mode (mode.id)}<option value={mode.id}>{mode.label}</option>{/each}
    </select>
    {#if connections.length}
      <button type="button" aria-pressed={showConnections} disabled={!ready}
        onclick={() => { showConnections = !showConnections; }}>Connections</button>
    {/if}
    <button class="rotate" type="button" aria-label="Auto-rotate" aria-pressed={autoRotate} disabled={!ready}
      title="Auto-rotate" onclick={() => { autoRotate = !autoRotate; }}><Icon name="auto-rotate" size={15} /></button>
    <button type="button" disabled={!ready} onclick={() => plot?.reset()}>Reset view</button>
    </MobileOptions>
  </figcaption>
  <div class="plot">
    <VectorPlot bind:this={plot} bind:status={plotStatus} label="Interactive three-dimensional search result graph"
      {points} {thumbnailClient} {colorMode} {autoRotate} connections={showConnections ? connections : undefined} {activePoint} {activeNeighbors}
      {onHover} onSelect={openPoint} />
    {#if ready}
      <VectorLegend {points} mode={colorMode} />
    {:else}
      <p role="status">{plotStatus === 'unavailable' ? '3D rendering is unavailable in this browser.' : 'Starting 3D view…'}</p>
    {/if}
  </div>
  <div class="graph-detail" title={activePoint?.file.path}>{activePoint?.file.entry?.name ?? 'Select a point to open its file.'}</div>
</figure>

<style>
  figure { display: flex; flex-direction: column; min-width: 0; min-height: 0; margin: 0; overflow: hidden; border: 1px solid var(--drive-border); border-radius: 0.55rem; background: var(--drive-bg); }
  figcaption { display: flex; flex-wrap: wrap; align-items: center; gap: 0.3rem; padding: 0.42rem 0.55rem; font-size: 0.76rem; }
  figcaption strong { margin-inline-end: auto; }
  button, select { padding: 0.18rem 0.36rem; border: 1px solid var(--drive-border); border-radius: 0.35rem; background: var(--drive-panel); color: var(--drive-text); font: inherit; }
  .rotate { display: inline-grid; place-items: center; }
  button:hover:enabled { background: var(--drive-hover); }
  button[aria-pressed='true'] { border-color: var(--drive-accent); background: var(--drive-selected); }
  button:disabled { opacity: 0.5; }
  .plot { position: relative; flex: 1; min-height: 0; overflow: hidden; background: radial-gradient(ellipse at 48% 42%, #1c2b43 0%, #111b2c 46%, #0a111d 88%); }
  .plot p { position: absolute; inset: 0; display: grid; place-content: center; margin: 0; padding: 0.75rem; color: #d3dded; font-size: 0.8rem; text-align: center; }
  .graph-detail { overflow: hidden; padding: 0.3rem 0.55rem; color: var(--drive-muted); font-size: 0.75rem; text-overflow: ellipsis; white-space: nowrap; }
</style>
