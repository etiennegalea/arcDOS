<script lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { SearchHit, SearchLink } from '../gen/arcdos/search/v1/search_pb';

  let { hits, links, query, activeId, onHover, onFocus, onOpen }: {
    hits: SearchHit[];
    links: SearchLink[];
    query: string;
    activeId: string;
    onHover: (id: string) => void;
    onFocus: (id: string) => void;
    onOpen: (entry: Entry) => void;
  } = $props();

  let width = $state(560);
  let height = $state(240);
  const centerX = $derived(width / 2);
  const centerY = $derived(height / 2);
  const maxRadius = $derived(Math.max(0, Math.min(centerX, centerY) - 16));
  const innerRadius = $derived(Math.min(30, maxRadius / 2));
  const goldenAngle = Math.PI * (3 - Math.sqrt(5));

  const nodes = $derived.by(() => {
    const matches = hits.flatMap(({ entry, semanticDistance }) =>
      entry && semanticDistance !== undefined && Number.isFinite(semanticDistance)
        ? [{ entry, distance: Math.max(0, Math.min(1, semanticDistance)) }]
        : []);
    return matches.sort((a, b) => a.distance - b.distance).map((match, index) => {
      const angle = index * goldenAngle - Math.PI / 2;
      const radius = innerRadius + (maxRadius - innerRadius) * match.distance;
      return {
        ...match,
        x: centerX + Math.cos(angle) * radius,
        y: centerY + Math.sin(angle) * radius
      };
    });
  });
  const nodeById = $derived(new Map(nodes.map((node) => [node.entry.entryId, node])));
  const edges = $derived(links.flatMap((link) => {
    const source = nodeById.get(link.sourceId);
    const target = nodeById.get(link.targetId);
    return source && target ? [{ ...link, source, target }] : [];
  }));
  const activeNode = $derived(nodeById.get(activeId));
</script>

{#if nodes.length}
  <figure aria-label="Embedding graph">
    <figcaption>
      <strong>Related results</strong>
      <span>Less related results are farther from the query and more opaque.</span>
    </figcaption>
    <div class="plot" bind:clientWidth={width} bind:clientHeight={height}>
      <svg viewBox="0 0 {width} {height}" preserveAspectRatio="none" aria-hidden="true">
        {#each [0.4, 0.7, 1] as scale (scale)}
          <circle cx={centerX} cy={centerY} r={maxRadius * scale} class="guide" />
        {/each}
        {#each nodes as node (node.entry.entryId)}
          <line class="query-edge" class:highlight={activeId === node.entry.entryId}
            x1={centerX} y1={centerY} x2={node.x} y2={node.y} />
        {/each}
        {#each edges as edge (`${edge.sourceId}:${edge.targetId}`)}
          <line class="result-edge"
            class:highlight={activeId === edge.sourceId || activeId === edge.targetId}
            x1={edge.source.x} y1={edge.source.y} x2={edge.target.x} y2={edge.target.y} />
        {/each}
      </svg>
      <span class="query-node" title={query} aria-label={`Query: ${query}`}>Query</span>
      {#each nodes as node (node.entry.entryId)}
        <button type="button" class="node" class:highlighted={activeId === node.entry.entryId}
          aria-label={`Open ${node.entry.name} from graph`}
          title={node.entry.name}
          style:left={`${node.x / (width || 1) * 100}%`}
          style:top={`${node.y / (height || 1) * 100}%`}
          style:--node-opacity={0.3 + 0.7 * node.distance}
          onpointerenter={() => onHover(node.entry.entryId)}
          onpointerleave={() => onHover('')}
          onfocus={() => onFocus(node.entry.entryId)}
          onblur={() => onFocus('')}
          onclick={() => onOpen(node.entry)}
        ><span></span></button>
      {/each}
    </div>
    <div class="graph-detail">
      {#if activeNode}{activeNode.entry.name}{:else}Select a point to open its file.{/if}
    </div>
  </figure>
{/if}

<style>
  figure {
    display: flex;
    flex-direction: column;
    min-width: 0;
    min-height: 0;
    margin: 0;
    border: 1px solid var(--drive-border);
    border-radius: 0.55rem;
    background: var(--drive-bg);
  }
  figcaption {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0.2rem 0.65rem;
    padding: 0.48rem 0.65rem;
    color: var(--drive-muted);
    font-size: 0.76rem;
  }
  figcaption strong { color: var(--drive-text); }
  .plot { position: relative; flex: 1; }
  svg { position: absolute; inset: 0; width: 100%; height: 100%; }
  .guide { fill: none; stroke: var(--drive-border); stroke-width: 1; }
  .query-edge, .result-edge { stroke-width: 1; vector-effect: non-scaling-stroke; }
  .query-edge { stroke: var(--drive-muted); opacity: 0.26; }
  .result-edge { stroke: var(--drive-accent); opacity: 0.55; }
  .highlight { stroke: var(--drive-accent); stroke-width: 2; opacity: 0.95; }
  .query-node, .node { position: absolute; transform: translate(-50%, -50%); }
  .query-node {
    top: 50%;
    left: 50%;
    padding: 0.15rem 0.35rem;
    border: 1px solid var(--drive-accent);
    border-radius: 1rem;
    background: var(--drive-bg);
    color: var(--drive-accent-text);
    font-size: 0.69rem;
  }
  .node {
    display: grid;
    width: 1.5rem;
    height: 1.5rem;
    place-items: center;
    padding: 0;
    border: 0;
    border-radius: 50%;
    background: transparent;
    cursor: pointer;
  }
  .node span {
    width: 0.75rem;
    height: 0.75rem;
    border: 1px solid var(--drive-bg);
    border-radius: 50%;
    background: var(--drive-accent);
    opacity: var(--node-opacity);
  }
  .node.highlighted, .node:focus-visible { z-index: 1; outline: 1px solid var(--drive-accent); }
  .node.highlighted span { opacity: 1; }
  .graph-detail {
    flex: none;
    overflow: hidden;
    padding: 0.3rem 0.65rem;
    color: var(--drive-muted);
    font-size: 0.75rem;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
