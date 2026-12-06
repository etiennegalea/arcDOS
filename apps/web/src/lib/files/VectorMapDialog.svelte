<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import { VectorSpace, type VectorFile } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';
  import PaneResize from './PaneResize.svelte';
  import { colorGroup, colorLabel, groupColor, layoutFiles, projectedConnections, projectedNeighbors, spaceLabel, type ColorMode, type Point } from './vector-map';
  import type { createVectorRenderer } from './vector-renderer';

  let { client, onClose, onOpen }: { client: FileClient; onClose: () => void; onOpen: (entry: Entry) => void } = $props();
  const titleId = $props.id();
  const spaces = [VectorSpace.TEXT, VectorSpace.IMAGE, VectorSpace.UNSPECIFIED];
  const listPageSize = 30;
  const sidebarMinimum = 200;
  const pathOrder = new Intl.Collator(undefined, { numeric: true });
  let dialog: HTMLDialogElement;
  let canvas: HTMLCanvasElement;
  let renderer = $state.raw<ReturnType<typeof createVectorRenderer>>();
  let files = $state.raw<VectorFile[]>([]);
  let colorMode = $state<ColorMode>('extension');
  let showConnections = $state(true);
  let autoRotate = $state(false);
  let bodyWidth = $state(0);
  let sidebarWidth = $state<number>();
  let measuredSidebarWidth = $state(0);
  let space = $state<VectorSpace>();
  let query = $state('');
  let selectedId = $state('');
  let hoveredId = $state('');
  let listOffset = $state(0);
  let loading = $state(true);
  let loaded = $state(0);
  let attempt = $state(0);
  let graphUnavailable = $state(false);
  let error = $state('');

  const points = $derived(layoutFiles(files));
  const embedded = $derived(points.reduce((count, point) => count + Number(Boolean(point.space)), 0));
  const term = $derived(query.trim().toLowerCase());
  const visible = $derived(!term && space === undefined ? points : points.filter(({ file }) =>
    (space === undefined || (file.position?.space ?? VectorSpace.UNSPECIFIED) === space)
    && (!term || file.path.toLowerCase().includes(term) || file.tags.some((tag) => tag.toLowerCase().includes(term)))));
  const byId = $derived(new Map(visible.map((point) => [point.id, point])));
  const sorted = $derived([...visible].sort((a, b) => pathOrder.compare(a.file.path, b.file.path)));
  const selected = $derived(byId.get(selectedId));
  const hovered = $derived(byId.get(hoveredId));
  const neighbors = $derived(selected ? projectedNeighbors(visible, selected) : []);
  const connections = $derived(projectedConnections(visible));
  const sidebarMaximum = $derived(Math.min(600, Math.max(sidebarMinimum, bodyWidth - 320)));
  const legend = $derived.by(() => {
    const counts = new SvelteMap<string, number>();
    for (const { file } of visible) {
      const group = colorGroup(file, colorMode);
      counts.set(group, (counts.get(group) ?? 0) + 1);
    }
    return [...counts].sort(([a, first], [b, second]) => second - first || a.localeCompare(b));
  });

  onMount(() => {
    dialog.showModal();
    let mounted = true;
    function unavailable() {
      renderer?.dispose();
      renderer = undefined;
      graphUnavailable = true;
    }
    void import('./vector-renderer').then(({ createVectorRenderer }) => {
      if (mounted) renderer = createVectorRenderer(canvas, (id) => { hoveredId = id; }, selectNode, unavailable);
    }).catch(() => { if (mounted) unavailable(); });
    return () => {
      mounted = false;
      renderer?.dispose();
      dialog.close();
    };
  });

  $effect(() => {
    void attempt;
    const request = new AbortController();
    void load(client, request.signal);
    return () => request.abort();
  });

  $effect(() => { renderer?.setPoints(visible, untrack(() => colorMode)); });
  $effect(() => { renderer?.setColors(colorMode); });
  $effect(() => { renderer?.setAutoRotate(autoRotate); });
  $effect(() => { renderer?.setConnections(showConnections ? connections : undefined); });
  $effect(() => { renderer?.highlight(hovered ?? selected, hovered && hovered.id !== selectedId ? [] : neighbors); });

  async function load(workspace: FileClient, signal: AbortSignal) {
    loading = true;
    error = '';
    loaded = 0;
    const collected = new SvelteMap<string, VectorFile>();
    const seenTokens = new SvelteSet<string>();
    let token = '';
    try {
      do {
        const page = await workspace.search.listVectorFiles({ pageToken: token }, rpcOptions(signal));
        if (signal.aborted) return;
        for (const file of page.files) {
          if (file.entry?.entryId && file.entry.kind === EntryKind.FILE && !file.entry.trashed) collected.set(file.entry.entryId, file);
        }
        loaded = collected.size;
        token = page.nextPageToken;
        if (token && seenTokens.has(token)) throw new Error('The file map page cursor did not advance.');
        seenTokens.add(token);
      } while (token);
      files = [...collected.values()];
    } catch (failure) {
      if (!signal.aborted) error = fileError(failure);
    } finally {
      if (!signal.aborted) loading = false;
    }
  }

  function selectNode(id: string) {
    selectedId = id;
    const point = byId.get(id);
    if (point) renderer?.focus(point);
  }

  function resetResults() {
    listOffset = 0;
    hoveredId = '';
  }

  function openSelected(point: Point) {
    if (point.file.entry) onOpen(point.file.entry);
  }
</script>

<dialog bind:this={dialog} aria-labelledby={titleId} onclose={onClose}>
  <div class="map-shell">
    <header class="map-header">
      <div>
        <h2 id={titleId}>File map</h2>
        {#if !loading && !error}
          <p>{points.length.toLocaleString()} {points.length === 1 ? 'file' : 'files'} · {embedded.toLocaleString()} with embeddings</p>
        {/if}
      </div>
      <button class="icon-button" type="button" aria-label="Close file map" onclick={() => dialog.close()}><Icon name="close" /></button>
    </header>
    <div class="map-toolbar">
      <label>Color by
        <select bind:value={colorMode}>
          <option value="extension">File extension</option>
          <option value="tag">Tag</option>
        </select>
      </label>
      <label>Embedding space
        <select bind:value={space} onchange={resetResults}>
          <option value={undefined}>All files</option>
          {#each spaces as option (option)}<option value={option}>{spaceLabel(option)}</option>{/each}
        </select>
      </label>
      <button type="button" aria-pressed={showConnections} disabled={!renderer || !visible.length}
        title="Show links between nearest points in the same embedding space"
        onclick={() => { showConnections = !showConnections; }}>
        <Icon name="network" size={15} /> Connections
      </button>
      <button type="button" disabled={!renderer || !visible.length} onclick={() => renderer?.reset()}>
        <Icon name="refresh" size={15} /> Reset view
      </button>
      <button type="button" aria-pressed={autoRotate} disabled={!renderer || !visible.length}
        title="Rotate clockwise. Pauses while the mouse is over the map."
        onclick={() => { autoRotate = !autoRotate; }}>Auto-rotate</button>
    </div>
    <div class="map-body" bind:clientWidth={bodyWidth}
      style:--map-sidebar-width={sidebarWidth === undefined ? undefined : `${sidebarWidth}px`}
      style:--map-sidebar-max={`${sidebarMaximum}px`}>
      <div class="map-viewport" aria-busy={loading}>
        <canvas bind:this={canvas} aria-label="Interactive three-dimensional file embedding graph. Use arrow keys to orbit and plus or minus to zoom."
          tabindex={renderer && visible.length ? 0 : undefined}
          class:ready={renderer && !loading && !error && visible.length > 0}></canvas>
        {#if loading}
          <p class="canvas-message" role="status">{loaded ? `Loading files… ${loaded.toLocaleString()} found` : 'Loading files…'}</p>
        {:else if error}
          <div class="canvas-message" role="alert"><p>{error}</p><button type="button" onclick={() => { attempt += 1; }}>Try again</button></div>
        {:else if !points.length}
          <p class="canvas-message" role="status">No files have been discovered in this workspace yet.</p>
        {:else if !visible.length}
          <p class="canvas-message" role="status">No files match these filters.</p>
        {:else if graphUnavailable}
          <p class="canvas-message" role="status">3D rendering is unavailable in this browser. You can still browse the file list.</p>
        {:else if !renderer}
          <p class="canvas-message" role="status">Starting 3D view…</p>
        {:else}
          <ul class="legend" aria-label="Color legend">
            {#each legend.slice(0, 8) as [group, count] (group)}
              <li><span class="swatch" style:--swatch={groupColor(group)}></span><span>{colorLabel(group, colorMode)}</span><small>{count.toLocaleString()}</small></li>
            {/each}
            {#if legend.length > 8}<li>+{legend.length - 8} more</li>{/if}
          </ul>
          {#if hovered}<span class="canvas-name" title={hovered.file.path}>{hovered.file.entry?.name}</span>{/if}
        {/if}
      </div>
      <PaneResize panel="map-sidebar" width={measuredSidebarWidth} minimum={sidebarMinimum} maximum={sidebarMaximum}
        onResize={(width) => { sidebarWidth = width; }} />
      <aside id="drive-map-sidebar" class="map-files" aria-label="Files in map" bind:offsetWidth={measuredSidebarWidth}>
        <label class="filter">
          <Icon name="search" size={16} />
          <input type="search" aria-label="Filter map files" placeholder="Filter by path or tag" bind:value={query} oninput={resetResults} />
        </label>
        {#if selected}
          <section class="selection" aria-label="Selected file">
            <h3>{selected.file.entry?.name}</h3>
            <p>{selected.file.path}</p>
            <p>{spaceLabel(selected.file.position?.space)}{#if selected.file.tags.length} · {selected.file.tags.join(', ')}{/if}</p>
            {#if neighbors.length}<p>{neighbors.length} nearest in this projection</p>{/if}
            <div class="selection-actions">
              <button type="button" onclick={() => openSelected(selected!)}>Open file</button>
              <button type="button" disabled={!renderer} onclick={() => renderer?.focus(selected!)}>Focus point</button>
            </div>
          </section>
        {/if}
        <div class="file-list">
          <ul aria-label="Map files">
            {#each sorted.slice(listOffset, listOffset + listPageSize) as point (point.id)}
              <li>
                <button type="button" aria-pressed={selectedId === point.id} class:hovered={hoveredId === point.id}
                  onpointerenter={() => { hoveredId = point.id; }} onpointerleave={() => { hoveredId = ''; }}
                  onclick={() => selectNode(point.id)}>
                  <span class="swatch" style:--swatch={groupColor(colorGroup(point.file, colorMode))}></span>
                  <span><strong>{point.file.entry?.name}</strong><small>{point.file.path}</small></span>
                </button>
              </li>
            {/each}
          </ul>
        </div>
        {#if sorted.length > listPageSize}
          <nav class="file-pages" aria-label="Map file pages">
            <button type="button" aria-label="Previous files" disabled={!listOffset} onclick={() => { listOffset -= listPageSize; }}><Icon name="chevron-left" size={15} /></button>
            <span>{listOffset + 1}–{Math.min(listOffset + listPageSize, sorted.length)} of {sorted.length.toLocaleString()}</span>
            <button type="button" aria-label="Next files" disabled={listOffset + listPageSize >= sorted.length} onclick={() => { listOffset += listPageSize; }}><Icon name="chevron-right" size={15} /></button>
          </nav>
        {/if}
      </aside>
    </div>
  </div>
</dialog>

<style>
  dialog {
    box-sizing: border-box;
    width: min(78rem, calc(100vw - 1.5rem));
    height: min(51rem, calc(100dvh - 1.5rem));
    max-width: none;
    max-height: none;
    padding: 0;
    overflow: hidden;
    border: 1px solid var(--drive-border);
    border-radius: 0.95rem;
    background: var(--drive-panel);
    color: var(--drive-text);
    box-shadow: 0 1.5rem 5rem var(--drive-shadow);
  }
  dialog::backdrop { background: var(--drive-scrim); backdrop-filter: blur(5px); }
  .map-shell { display: grid; height: 100%; grid-template-rows: auto auto minmax(0, 1fr); }
  .map-header, .map-toolbar { display: flex; align-items: center; gap: 0.7rem; padding: 0.7rem 1rem; }
  .map-header { justify-content: space-between; border-bottom: 1px solid var(--drive-border); }
  .map-header h2, .selection h3 { margin: 0; font-size: 1.05rem; }
  .map-header p, .selection p { margin: 0.24rem 0 0; color: var(--drive-muted); font-size: 0.8rem; }
  .map-toolbar { flex-wrap: wrap; border-bottom: 1px solid var(--drive-border); }
  .map-toolbar label { display: flex; align-items: center; flex-wrap: wrap; gap: 0.35rem; font-size: 0.8rem; color: var(--drive-muted); }
  button, select { display: inline-flex; min-height: 2rem; align-items: center; justify-content: center; gap: 0.35rem; padding: 0.25rem 0.55rem; border: 1px solid var(--drive-border); border-radius: 0.4rem; background: var(--drive-surface); color: var(--drive-text); font: inherit; font-size: 0.8rem; }
  button:hover:enabled { background: var(--drive-hover); }
  button[aria-pressed='true'] { border-color: var(--drive-accent); background: var(--drive-selected); }
  button:disabled { opacity: 0.5; }
  .map-body {
    --map-sidebar-track: min(var(--map-sidebar-width, clamp(15rem, 27vw, 21rem)), var(--map-sidebar-max));
    position: relative;
    display: grid;
    min-height: 0;
    grid-template-columns: minmax(0, 1fr) var(--map-sidebar-track);
  }
  .map-viewport { position: relative; min-height: 0; overflow: hidden; background: radial-gradient(ellipse at 48% 42%, #1c2b43 0%, #111b2c 46%, #0a111d 88%); color: #e2e8f0; }
  canvas { display: block; width: 100%; height: 100%; opacity: 0; touch-action: none; transition: opacity 240ms ease-out; }
  canvas.ready { opacity: 1; cursor: grab; }
  canvas.ready:active { cursor: grabbing; }
  canvas:focus-visible { outline: 2px solid #b5cfff; outline-offset: -3px; }
  .canvas-message { position: absolute; inset: 0; display: grid; place-content: center; justify-items: center; gap: 0.5rem; margin: 0; padding: 1.5rem; text-align: center; }
  .canvas-message p { margin: 0; }
  .legend, .canvas-name { position: absolute; max-width: calc(100% - 1.5rem); padding: 0.22rem 0.45rem; border-radius: 0.35rem; background: #101a2cec; color: #d3dded; font-size: 0.75rem; pointer-events: none; }
  .canvas-name { inset: 0.75rem auto auto 0.75rem; overflow: hidden; font-weight: 650; text-overflow: ellipsis; white-space: nowrap; }
  .map-files { display: flex; min-height: 0; min-width: 0; flex-direction: column; overflow: auto; border-left: 1px solid var(--drive-border); }
  .filter { display: flex; flex: none; align-items: center; gap: 0.4rem; margin: 0.7rem; padding: 0.15rem 0.45rem; border: 1px solid var(--drive-border); border-radius: 0.46rem; color: var(--drive-muted); }
  .filter input { min-width: 0; width: 100%; padding: 0.32rem 0; border: 0; background: transparent; color: var(--drive-text); font: inherit; font-size: 0.85rem; }
  .filter:focus-within { outline: 1px solid var(--drive-accent); }
  .filter input:focus { outline: none; }
  .selection { flex: none; padding: 0.5rem 0.75rem 0.65rem; border-bottom: 1px solid var(--drive-border); background: var(--drive-bg); overflow-wrap: anywhere; }
  .selection-actions { display: flex; flex-wrap: wrap; gap: 0.4rem; margin-top: 0.5rem; }
  ul { margin: 0; padding: 0; list-style: none; }
  .legend { display: flex; flex-wrap: wrap; align-items: center; gap: 0.18rem 0.65rem; inset: auto auto 0.75rem 0.75rem; }
  .legend li { display: flex; min-width: 0; align-items: center; gap: 0.28rem; }
  .legend li span:nth-child(2) { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .legend small { color: #b6c4d9; }
  small { color: var(--drive-muted); }
  .swatch { display: inline-block; flex: none; width: 0.66rem; height: 0.66rem; border: 1px solid #53617b77; border-radius: 50%; background: var(--swatch); }
  .file-list { flex: 1 0 6rem; min-height: 0; overflow: auto; padding: 0.2rem 0.45rem; }
  .file-list button { width: 100%; justify-content: flex-start; gap: 0.45rem; padding: 0.34rem; border-color: transparent; background: transparent; text-align: left; }
  .file-list button:is([aria-pressed='true'], .hovered) { border-color: var(--drive-accent); background: var(--drive-selected); }
  .file-list button > span:nth-child(2) { min-width: 0; }
  .file-list strong, .file-list small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .file-pages { display: flex; flex: none; align-items: center; justify-content: space-between; gap: 0.25rem; padding: 0.35rem 0.65rem; border-top: 1px solid var(--drive-border); color: var(--drive-muted); font-size: 0.76rem; }
  @media (max-width: 660px) {
    .map-body { grid-template: minmax(0, 1.2fr) minmax(0, 1fr) / minmax(0, 1fr); }
    .map-files { border-top: 1px solid var(--drive-border); border-left: 0; }
  }
  @media (prefers-reduced-motion: reduce) { canvas { transition: none; } }
</style>
