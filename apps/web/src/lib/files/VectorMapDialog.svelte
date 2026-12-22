<script lang="ts">
  import { onMount, tick } from 'svelte';
  import { SvelteMap, SvelteSet } from 'svelte/reactivity';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import { VectorSpace, type ImageNeighbor, type VectorFile } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';
  import MobileOptions from './MobileOptions.svelte';
  import PaneResize from './PaneResize.svelte';
  import VectorLegend from './VectorLegend.svelte';
  import VectorPlot, { type PlotStatus } from './VectorPlot.svelte';
  import type { IndexedPoint } from './vector-connections.worker';
  import { colorGroup, colorModes, groupColor, layoutFiles, projectedConnections, projectedNeighbors, spaceLabel, supportsImageTopic, type ColorMode, type Connection, type Point } from './vector-map';

  let { client, vaultUnlocked, busy = $bindable(false), onClose, onOpen, onTopicsChanged }: {
    client: FileClient;
    vaultUnlocked: boolean;
    busy?: boolean;
    onClose: () => void;
    onOpen: (entry: Entry) => void;
    onTopicsChanged?: () => void;
  } = $props();
  const titleId = $props.id();
  const spaces = [VectorSpace.TEXT, VectorSpace.IMAGE, VectorSpace.UNSPECIFIED];
  const listPageSize = 30;
  const connectionWorkerThreshold = 1000;
  const sidebarMinimum = 200;
  const topicBatchLimit = 32;
  const canvasPreference = 'arcdos.file-map-canvas';
  const pathOrder = new Intl.Collator(undefined, { numeric: true });
  let dialog: HTMLDialogElement;
  let plot: ReturnType<typeof VectorPlot>;
  let plotStatus = $state<PlotStatus>('loading');
  let files = $state.raw<VectorFile[]>([]);
  let view = $state<'embeddings' | 'topics'>('embeddings');
  let colorMode = $state<ColorMode>('extension');
  let showConnections = $state(true);
  let showThumbnails = $state(true);
  let vaultOnly = $state(false);
  let compact = $state(false);
  let autoRotate = $state(true);
  let lightCanvas = $state(false);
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
  let error = $state('');
  let calculated = $state.raw<{ points: Point[]; pairs: Connection[] }>();
  let imageMatches = $state.raw<{ source: Point; matches: ImageNeighbor[]; error?: string }>();
  let batchMode = $state(false);
  let batchIds = $state<string[]>([]);
  let topicTargets = $state.raw<Entry[]>([]);
  let topicAction = $state<'assign' | 'clear' | 'automatic'>('assign');
  let topicValue = $state('');
  let topicError = $state('');
  let topicNotice = $state('');
  let savingTopic = $state(false);
  let topicRequest: AbortController | undefined;

  const topicMode = $derived(view === 'topics');
  const pointColor = $derived(topicMode ? 'topic' : colorMode);
  const mapFiles = $derived(vaultUnlocked
    ? vaultOnly ? files.filter((file) => file.entry?.hidden) : files
    : files.filter((file) => !file.entry?.hidden));
  const points = $derived(layoutFiles(mapFiles, topicMode));
  const sortedPoints = $derived([...points].sort((a, b) => pathOrder.compare(a.file.path, b.file.path)));
  const embedded = $derived(points.reduce((count, point) => count + Number(Boolean(point.space)), 0));
  const term = $derived(query.trim().toLowerCase());
  const visible = $derived(!term && (topicMode || space === undefined) ? points : points.filter(({ file }) =>
    (topicMode || space === undefined || (file.position?.space ?? VectorSpace.UNSPECIFIED) === space)
    && (!term || file.path.toLowerCase().includes(term)
      || file.tags.some((tag) => tag.toLowerCase().includes(term))
      || file.imageTopic?.includes(term))));
  const byId = $derived(new Map(visible.map((point) => [point.id, point])));
  const sorted = $derived(visible === points ? sortedPoints : sortedPoints.filter((point) => byId.has(point.id)));
  const selected = $derived(byId.get(selectedId));
  const hovered = $derived(byId.get(hoveredId));
  const selectedImage = $derived(!topicMode && selected?.file.position?.space === VectorSpace.IMAGE ? selected : undefined);
  const relatedImages = $derived.by(() => {
    if (!selectedImage || imageMatches?.source !== selectedImage) return [];
    return imageMatches.matches.flatMap((match) => {
      const point = byId.get(match.entryId);
      return point?.file.entry?.revision === match.revision && point.space === selectedImage.space ? [point] : [];
    });
  });
  const neighbors = $derived(selectedImage ? relatedImages : selected ? projectedNeighbors(visible, selected) : []);
  const projected = $derived(visible.filter((point) =>
    point.space && (topicMode || point.file.position?.space !== VectorSpace.IMAGE)));
  const useWorker = $derived(projected.length >= connectionWorkerThreshold);
  const connections = $derived.by(() => {
    if (!showConnections) return undefined;
    if (!useWorker) return projectedConnections(projected);
    return calculated?.points === projected ? calculated.pairs : [];
  });
  const calculating = $derived(showConnections && useWorker && calculated?.points !== projected);
  const sidebarMaximum = $derived(Math.min(600, Math.max(sidebarMinimum, bodyWidth - 320)));
  const plotReady = $derived(plotStatus === 'ready');

  $effect(() => { busy = loading || calculating || savingTopic; });

  onMount(() => {
    try { lightCanvas = localStorage.getItem(canvasPreference) === 'light'; }
    catch { /* The canvas still works without saved preferences. */ }
    dialog.showModal();
    return () => {
      topicRequest?.abort();
      dialog.close();
    };
  });

  function toggleCanvasTheme() {
    lightCanvas = !lightCanvas;
    try { localStorage.setItem(canvasPreference, lightCanvas ? 'light' : 'dark'); }
    catch { /* Keep the choice for the current dialog. */ }
  }

  $effect(() => {
    void attempt;
    const request = new AbortController();
    void load(client, request.signal);
    return () => request.abort();
  });

  $effect(() => {
    const source = selectedImage;
    const entry = source?.file.entry;
    if (!source || !entry) return;
    imageMatches = undefined;
    const request = new AbortController();
    void client.search.getImageNeighbors({ entryId: entry.entryId, revision: entry.revision }, rpcOptions(request.signal))
      .then(({ neighbors }) => {
        if (!request.signal.aborted) imageMatches = { source, matches: neighbors };
      })
      .catch(() => {
        if (!request.signal.aborted) imageMatches = { source, matches: [], error: 'Visual matches are unavailable.' };
      });
    return () => request.abort();
  });

  $effect(() => {
    if (!calculating) return;
    const current = projected;
    let worker: Worker | undefined;
    let cancelled = false;
    const timer = window.setTimeout(() => {
      function fallback() {
        worker?.terminate();
        if (!cancelled) calculated = { points: current, pairs: projectedConnections(current) };
      }

      try {
        worker = new Worker(new URL('./vector-connections.worker.ts', import.meta.url), { type: 'module' });
        worker.onmessage = ({ data }: MessageEvent<Uint32Array>) => {
          worker?.terminate();
          if (cancelled) return;
          const pairs: Connection[] = [];
          for (let index = 0; index < data.length; index += 2) pairs.push([current[data[index]], current[data[index + 1]]]);
          calculated = { points: current, pairs };
        };
        worker.onerror = (event) => { event.preventDefault(); fallback(); };
        worker.onmessageerror = fallback;
        worker.postMessage(current.map(({ id, space, position }, index): IndexedPoint => ({ id, space, position, index })));
      } catch {
        fallback();
      }
    }, 100);
    return () => {
      cancelled = true;
      clearTimeout(timer);
      worker?.terminate();
    };
  });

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
    if (point) plot?.focus(point);
  }

  function resetResults() {
    listOffset = 0;
    hoveredId = '';
  }

  function openSelected(point: Point) {
    if (point.file.entry) onOpen(point.file.entry);
  }

  function changeView() {
    resetResults();
    batchMode = false;
    batchIds = [];
    if (!savingTopic) topicTargets = [];
  }

  async function toggleVaultOnly() {
    vaultOnly = !vaultOnly;
    changeView();
    topicNotice = '';
    if (!selected) selectedId = '';
    await tick();
    if (selected) plot?.focus(selected);
    else plot?.reset();
  }

  function toggleBatch(id: string) {
    if (batchIds.includes(id)) batchIds = batchIds.filter((selected) => selected !== id);
    else if (batchIds.length < topicBatchLimit) batchIds = [...batchIds, id];
  }

  function editTopics(targets: Entry[], topic = '') {
    topicTargets = targets;
    topicAction = 'assign';
    topicValue = topic;
    topicError = '';
    topicNotice = '';
  }

  function editBatch() {
    const ids = new Set(batchIds);
    const targets = files.flatMap((file) => file.entry && ids.has(file.entry.entryId) ? [file.entry] : []);
    if (targets.length) editTopics(targets);
  }

  async function saveTopics(event: SubmitEvent) {
    event.preventDefault();
    if (savingTopic || !topicTargets.length || (topicAction === 'assign' && !topicValue.trim())) return;
    const request = new AbortController();
    topicRequest = request;
    savingTopic = true;
    topicError = '';
    const targets = topicTargets;
    const requested = topicAction === 'automatic' ? undefined : topicAction === 'clear' ? '' : topicValue.trim();
    try {
      const { topic } = await client.search.setImageTopics({
        targets: targets.map((entry) => ({ entryId: entry.entryId, expectedRevision: entry.revision })),
        topic: requested
      }, rpcOptions(request.signal));
      if (request.signal.aborted) return;
      const edited = new Set(targets.map((entry) => entry.entryId));
      files = files.map((file) => file.entry && edited.has(file.entry.entryId)
        ? { ...file, imageTopic: topic ?? file.suggestedImageTopic, imageTopicManual: topic !== undefined }
        : file);
      resetResults();
      topicTargets = [];
      batchMode = false;
      batchIds = [];
      topicNotice = targets.length === 1 ? 'Image topic updated.' : `Updated topics for ${targets.length} images.`;
      onTopicsChanged?.();
    } catch (failure) {
      if (!request.signal.aborted) topicError = fileError(failure);
    } finally {
      if (!request.signal.aborted) {
        topicRequest = undefined;
        savingTopic = false;
      }
    }
  }
</script>

<dialog bind:this={dialog} aria-labelledby={titleId} onclose={onClose}>
  <div class="map-shell">
    <header class="map-header">
      <div>
        <h2 id={titleId}>File map</h2>
        {#if !loading && !error}
          <p>{points.length.toLocaleString()} {points.length === 1 ? 'file' : 'files'} · {embedded.toLocaleString()} {topicMode ? 'classified by topic' : 'with embeddings'}</p>
        {/if}
      </div>
      <button class="icon-button" type="button" aria-label="Close file map" title="Close file map"
        onclick={() => dialog.close()}><Icon name="close" /></button>
    </header>
    {#snippet mapFilter()}
      <label class="filter">
        <Icon name="search" size={16} />
        <input type="search" aria-label="Filter map files" placeholder="Filter by path, tag, or topic" bind:value={query} oninput={resetResults} />
      </label>
    {/snippet}
    <div class="map-toolbar">
      <MobileOptions label="Map options" icon="settings" active={Boolean(term) || space !== undefined} bind:compact>
      <label>View
        <select bind:value={view} onchange={changeView} disabled={savingTopic}>
          <option value="embeddings">Embeddings</option>
          <option value="topics">Topics</option>
        </select>
      </label>
      {#if !topicMode}
      <label>Color by
        <select bind:value={colorMode}>
          {#each colorModes as mode (mode.id)}<option value={mode.id}>{mode.label}</option>{/each}
        </select>
      </label>
      <label>Embedding space
        <select bind:value={space} onchange={resetResults}>
          <option value={undefined}>All files</option>
          {#each spaces as option (option)}<option value={option}>{spaceLabel(option)}</option>{/each}
        </select>
      </label>
      {/if}
      {#if compact}{@render mapFilter()}{/if}
      </MobileOptions>
      <div class="map-controls" role="group" aria-label="Map controls">
        {#if vaultUnlocked}
          <button class="icon-button vault-filter" type="button" aria-label="Vaulted items only"
            title="Vaulted items only" aria-pressed={vaultOnly} disabled={savingTopic}
            onclick={toggleVaultOnly}><Icon name="lock" size={17} /></button>
        {/if}
        <button class="icon-button" type="button" aria-label="Connections" aria-pressed={showConnections}
          aria-busy={calculating} disabled={!plotReady || !visible.length}
          title={topicMode ? 'Connections · Link images with the same primary topic' : 'Connections · Show text links and visual matches for the selected image'}
          onclick={() => { showConnections = !showConnections; }}><Icon name="network" size={17} /></button>
        <button class="icon-button" type="button" aria-label="Thumbnails" title="Thumbnails" aria-pressed={showThumbnails}
          disabled={!plotReady || !visible.length}
          onclick={() => { showThumbnails = !showThumbnails; }}><Icon name="image" size={17} /></button>
        <button class="icon-button" type="button" aria-label="Reset view" title="Reset view"
          disabled={!plotReady || !visible.length} onclick={() => plot?.reset()}><Icon name="refresh" size={17} /></button>
        <button class="icon-button" type="button" aria-label="Auto-rotate" title="Auto-rotate" aria-pressed={autoRotate}
          disabled={!plotReady || !visible.length}
          onclick={() => { autoRotate = !autoRotate; }}><Icon name="auto-rotate" size={17} /></button>
        <button class="icon-button" type="button" aria-label="Light canvas" aria-pressed={lightCanvas}
          title={lightCanvas ? 'Use dark canvas' : 'Use light canvas'} onclick={toggleCanvasTheme}>
          <Icon name={lightCanvas ? 'moon' : 'sun'} size={17} />
        </button>
      </div>
    </div>
    <div class="map-body" bind:clientWidth={bodyWidth}
      style:--map-sidebar-width={sidebarWidth === undefined ? undefined : `${sidebarWidth}px`}
      style:--map-sidebar-max={`${sidebarMaximum}px`}>
      <div class="map-viewport" class:light-canvas={lightCanvas} aria-busy={loading}>
        <VectorPlot bind:this={plot} bind:status={plotStatus} label={topicMode ? 'Interactive three-dimensional image topics graph' : 'Interactive three-dimensional file embedding graph'}
          points={visible} thumbnailClient={client} {showThumbnails} colorMode={pointColor} {autoRotate} {connections} {lightCanvas}
          activePoint={hovered ?? selected} activeNeighbors={hovered && hovered.id !== selectedId ? [] : neighbors}
          shown={!loading && !error} onHover={(id) => { hoveredId = id; }} onSelect={selectNode} />
        {#if loading}
          <p class="canvas-message" role="status">{loaded ? `Loading files… ${loaded.toLocaleString()} found` : 'Loading files…'}</p>
        {:else if error}
          <div class="canvas-message" role="alert"><p>{error}</p><button type="button" onclick={() => { attempt += 1; }}>Try again</button></div>
        {:else if !points.length}
          <p class="canvas-message" role="status">{vaultUnlocked && vaultOnly
            ? topicMode ? 'No vaulted images yet.' : 'No vaulted files yet.'
            : topicMode ? 'No supported images yet.' : 'No files have been discovered in this workspace yet.'}</p>
        {:else if !visible.length}
          <p class="canvas-message" role="status">No files match these filters.</p>
        {:else if plotStatus === 'unavailable'}
          <p class="canvas-message" role="status">3D rendering is unavailable in this browser. You can still browse the file list.</p>
        {:else if !plotReady}
          <p class="canvas-message" role="status">Starting 3D view…</p>
        {:else}
          <VectorLegend points={visible} mode={pointColor} />
          {#if hovered}<span class="canvas-name" title={hovered.file.path}>{hovered.file.entry?.name}</span>{/if}
        {/if}
      </div>
      <PaneResize panel="map-sidebar" width={measuredSidebarWidth} minimum={sidebarMinimum} maximum={sidebarMaximum}
        onResize={(width) => { sidebarWidth = width; }} />
      <aside id="drive-map-sidebar" class="map-files" aria-label="Files in map" bind:offsetWidth={measuredSidebarWidth}>
        {#if !compact}{@render mapFilter()}{/if}
        {#if topicMode && points.length}
          <div class="topic-actions">
            <button type="button" aria-pressed={batchMode} disabled={savingTopic || !!topicTargets.length}
              onclick={() => { batchMode = !batchMode; batchIds = []; }}>Select images</button>
            {#if batchMode}
              <button type="button" disabled={!batchIds.length || !!topicTargets.length} onclick={editBatch}>
                Edit topics ({batchIds.length})
              </button>
            {/if}
          </div>
        {/if}
        {#if topicNotice}<p class="topic-status" role="status">{topicNotice}</p>{/if}
        {#if topicTargets.length}
          <form class="topic-editor" aria-label="Edit image topics" onsubmit={saveTopics}>
            <p>{topicTargets.length === 1 ? topicTargets[0].name : `${topicTargets.length} selected images`}</p>
            <label>
              Topic action
              <select bind:value={topicAction} disabled={savingTopic}>
                <option value="assign">Assign a topic</option>
                <option value="clear">Mark as unclassified</option>
                <option value="automatic">Use automatic topic</option>
              </select>
            </label>
            {#if topicAction === 'assign'}
              <label>
                Topic
                <input type="text" maxlength="48" bind:value={topicValue} disabled={savingTopic} required />
              </label>
            {/if}
            {#if topicError}<p role="alert">{topicError}</p>{/if}
            <div class="selection-actions">
              <button type="submit" disabled={savingTopic || (topicAction === 'assign' && !topicValue.trim())}>Save topic</button>
              <button type="button" disabled={savingTopic} onclick={() => { topicTargets = []; }}>Cancel</button>
            </div>
          </form>
        {/if}
        {#if selected}
          <section class="selection" aria-label="Selected file">
            <h3>{selected.file.entry?.name}</h3>
            <p>{selected.file.path}</p>
            <p>{spaceLabel(selected.file.position?.space)}{#if selected.file.tags.length} · {selected.file.tags.join(', ')}{/if}</p>
            {#if selected.file.imageTopic}
              <p>Image topic · {selected.file.imageTopic} · {selected.file.imageTopicManual ? 'Manual' : 'Suggested'}</p>
            {:else if supportsImageTopic(selected.file)}
              <p>{selected.file.imageTopicManual ? 'Unclassified · Manual' : 'Unclassified'}</p>
            {/if}
            {#if topicMode && neighbors.length}
              <p>Linked by {selected.space}</p>
            {:else if selectedImage}
              {#if imageMatches?.source !== selectedImage}
                <p role="status">Loading visual matches…</p>
              {:else if imageMatches.error}
                <p role="status">{imageMatches.error}</p>
              {:else if !neighbors.length}
                <p>No visual matches in this view.</p>
              {:else}
                <ul class="related-images" aria-label="Visual matches">
                  {#each neighbors as point (point.id)}
                    <li><button type="button" onclick={() => selectNode(point.id)}>{point.file.entry?.name}</button></li>
                  {/each}
                </ul>
              {/if}
            {:else if neighbors.length}
              <p>{neighbors.length} nearest in this projection</p>
            {/if}
            <div class="selection-actions">
              <button type="button" onclick={() => openSelected(selected!)}>Open file</button>
              <button type="button" disabled={!plotReady} onclick={() => plot?.focus(selected!)}>Focus point</button>
              {#if supportsImageTopic(selected.file) && !batchMode}
                <button type="button" disabled={!!topicTargets.length}
                  onclick={() => { if (selected.file.entry) editTopics([selected.file.entry], selected.file.imageTopic); }}>Edit topic</button>
              {/if}
            </div>
          </section>
        {/if}
        <div class="file-list">
          <ul aria-label="Map files">
            {#each sorted.slice(listOffset, listOffset + listPageSize) as point (point.id)}
              <li>
                {#if batchMode && topicMode}
                  <input type="checkbox" aria-label={`Select ${point.file.path}`} checked={batchIds.includes(point.id)}
                    disabled={(!batchIds.includes(point.id) && batchIds.length >= topicBatchLimit) || !!topicTargets.length}
                    onchange={() => toggleBatch(point.id)} />
                {/if}
                <button type="button" aria-pressed={selectedId === point.id} class:hovered={hoveredId === point.id}
                  onpointerenter={() => { hoveredId = point.id; }} onpointerleave={() => { hoveredId = ''; }}
                  onclick={() => selectNode(point.id)}>
                  <span class="swatch" style:--swatch={groupColor(colorGroup(point.file, pointColor))}></span>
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
  .map-toolbar label:not(.filter) { display: flex; align-items: center; flex-wrap: wrap; gap: 0.35rem; font-size: 0.8rem; color: var(--drive-muted); }
  button, select { display: inline-flex; min-height: 2rem; align-items: center; justify-content: center; gap: 0.35rem; padding: 0.25rem 0.55rem; border: 1px solid var(--drive-border); border-radius: 0.4rem; background: var(--drive-surface); color: var(--drive-text); font: inherit; font-size: 0.8rem; }
  .map-controls { display: flex; gap: 0.35rem; }
  .icon-button { flex: none; width: 2rem; padding: 0; }
  button:hover:enabled { background: var(--drive-hover); }
  button[aria-pressed='true'] { border-color: var(--drive-accent); background: var(--drive-selected); }
  .vault-filter[aria-pressed='true'] { border-color: var(--drive-vault-border); background: var(--drive-vault-unlocked); color: var(--drive-vault-text); }
  button:disabled { opacity: 0.5; }
  .map-body {
    --map-sidebar-track: min(var(--map-sidebar-width, clamp(15rem, 27vw, 21rem)), var(--map-sidebar-max));
    position: relative;
    display: grid;
    min-height: 0;
    grid-template-columns: minmax(0, 1fr) var(--map-sidebar-track);
  }
  .map-viewport { position: relative; min-height: 0; overflow: hidden; background: radial-gradient(ellipse at 48% 42%, #1c2b43 0%, #111b2c 46%, #0a111d 88%); color: #e2e8f0; }
  .light-canvas {
    --plot-overlay: #f9fbfff5;
    --plot-border: #8da1bfaa;
    --plot-text: #1b2a41;
    --plot-muted: #495e7d;
    --plot-hover: #dfe9f8;
    --plot-focus: #315a93;
    background: radial-gradient(ellipse at 48% 42%, #fafcff 0%, #eaf0f9 52%, #d8e2f1 100%);
    color: var(--plot-text);
  }
  .canvas-message { position: absolute; inset: 0; display: grid; place-content: center; justify-items: center; gap: 0.5rem; margin: 0; padding: 1.5rem; text-align: center; }
  .canvas-message p { margin: 0; }
  .canvas-name { position: absolute; max-width: calc(100% - 1.5rem); padding: 0.22rem 0.45rem; border-radius: 0.35rem; background: var(--plot-overlay, #101a2cec); color: var(--plot-text, #d3dded); font-size: 0.75rem; pointer-events: none; }
  .canvas-name { inset: 0.75rem auto auto 0.75rem; overflow: hidden; font-weight: 650; text-overflow: ellipsis; white-space: nowrap; }
  .map-files { display: flex; min-height: 0; min-width: 0; flex-direction: column; overflow: auto; border-left: 1px solid var(--drive-border); }
  .filter { display: flex; flex: none; align-items: center; gap: 0.4rem; margin: 0.7rem; padding: 0.15rem 0.45rem; border: 1px solid var(--drive-border); border-radius: 0.46rem; color: var(--drive-muted); }
  .filter input { min-width: 0; width: 100%; padding: 0.32rem 0; border: 0; background: transparent; color: var(--drive-text); font: inherit; font-size: 0.85rem; }
  .filter:focus-within { outline: 1px solid var(--drive-accent); }
  .filter input:focus { outline: none; }
  .selection { flex: none; padding: 0.5rem 0.75rem 0.65rem; border-bottom: 1px solid var(--drive-border); background: var(--drive-bg); overflow-wrap: anywhere; }
  .selection-actions { display: flex; flex-wrap: wrap; gap: 0.4rem; margin-top: 0.5rem; }
  .topic-actions, .topic-editor { padding: 0.4rem 0.75rem; }
  .topic-actions { display: flex; flex-wrap: wrap; gap: 0.35rem; }
  .topic-status, .topic-editor p { margin: 0.2rem 0.75rem; color: var(--drive-muted); font-size: 0.8rem; }
  .topic-editor { display: grid; gap: 0.3rem; background: var(--drive-bg); border-block: 1px solid var(--drive-border); }
  .topic-editor label { display: grid; gap: 0.2rem; font-size: 0.8rem; }
  .topic-editor p { margin-inline: 0; overflow-wrap: anywhere; }
  .topic-editor input { min-width: 0; padding: 0.4rem; border: 1px solid var(--drive-border); border-radius: 0.4rem; background: var(--drive-surface); color: var(--drive-text); }
  ul { margin: 0; padding: 0; list-style: none; }
  .related-images { display: flex; flex-wrap: wrap; gap: 0.3rem; margin-top: 0.4rem; }
  .related-images button { min-height: 1.65rem; }
  small { color: var(--drive-muted); }
  .swatch { display: inline-block; flex: none; width: 0.66rem; height: 0.66rem; border: 1px solid #53617b77; border-radius: 50%; background: var(--swatch); }
  .file-list { flex: 1 0 6rem; min-height: 0; overflow: auto; padding: 0.2rem 0.45rem; }
  .file-list li { display: flex; align-items: center; gap: 0.25rem; }
  .file-list li > input { flex: none; }
  .file-list button { width: 100%; justify-content: flex-start; gap: 0.45rem; padding: 0.34rem; border-color: transparent; background: transparent; text-align: left; }
  .file-list button { min-width: 0; }
  .file-list button:is([aria-pressed='true'], .hovered) { border-color: var(--drive-accent); background: var(--drive-selected); }
  .file-list button > span:nth-child(2) { min-width: 0; }
  .file-list strong, .file-list small { display: block; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .file-pages { display: flex; flex: none; align-items: center; justify-content: space-between; gap: 0.25rem; padding: 0.35rem 0.65rem; border-top: 1px solid var(--drive-border); color: var(--drive-muted); font-size: 0.76rem; }
  @media (max-width: 660px) {
    .map-body { grid-template: minmax(0, 1.2fr) minmax(0, 1fr) / minmax(0, 1fr); }
    .map-files { border-top: 1px solid var(--drive-border); border-left: 0; }
  }
  @media (max-width: 630px) {
    .map-toolbar .filter { margin: 0; }
  }
</style>
