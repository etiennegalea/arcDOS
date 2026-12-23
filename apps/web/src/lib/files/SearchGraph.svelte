<script lang="ts">
  import { onDestroy } from 'svelte';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import { VectorSpace, type ImageNeighbor, type SearchLink } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import Preview from './Preview.svelte';
  import Icon from './Icon.svelte';
  import VectorPlot, { type PlotStatus } from './VectorPlot.svelte';
  import type { IndexedPoint } from './vector-connections.worker';
  import { colorModes, layoutFiles, projectedConnections, projectedNeighbors, parentPath, spaceLabel, supportsImageTopic, type ColorMode, type Connection, type Point } from './vector-map';
  let { client, rows, links, showMap, activeId, sheetHeight = $bindable(), selectedId = $bindable(), view = $bindable(),
    batchIds = $bindable(), batchMode = $bindable(), editingTopics = $bindable(), busy = $bindable(),
    onHover, onReveal, onOpen, onMenu, onTopicsChanged, onBatch }: {
    client: FileClient;
    rows: Point['file'][];
    links: SearchLink[];
    showMap: boolean;
    activeId: string;
    sheetHeight: number;
    selectedId: string;
    view: 'embeddings' | 'topics';
    batchIds: string[];
    batchMode: boolean;
    editingTopics: boolean;
    busy: boolean;
    onHover: (id: string) => void;
    onReveal: (id: string) => void;
    onOpen: (entry: Entry) => void;
    onMenu: (entry: Entry, anchor: HTMLButtonElement) => void;
    onTopicsChanged: (ids: Set<string>, topic?: string) => void;
    onBatch: () => void;
  } = $props();

  const connectionWorkerThreshold = 1000;
  let plot = $state<ReturnType<typeof VectorPlot>>();
  let plotStatus = $state<PlotStatus>('loading');
  let colorMode = $state<ColorMode>('type');
  let showConnections = $state(true);
  let showThumbnails = $state(true);
  let autoRotate = $state(true);
  let calculated = $state.raw<{ points: Point[]; pairs: Connection[] }>();
  let imageMatches = $state.raw<{ source: Point; matches: ImageNeighbor[]; error?: string }>();
  let topicTargets = $state.raw<Entry[]>([]);
  let topicAction = $state<'assign' | 'clear' | 'automatic'>('assign');
  let topicValue = $state('');
  let topicError = $state('');
  let topicNotice = $state('');
  let savingTopic = $state(false);
  let topicRequest: AbortController | undefined;

  const topicMode = $derived(view === 'topics');
  onDestroy(() => topicRequest?.abort());
  $effect(() => { editingTopics = !!topicTargets.length; });
  $effect(() => { busy = calculating || savingTopic; });
  const pointColor = $derived(topicMode ? 'topic' : colorMode);
  let mounted = $state(false);
  $effect(() => { if (showMap) mounted = true; });
  const visible = $derived(mounted ? layoutFiles(rows, topicMode) : []);
  const selectedFile = $derived(selectedId ? rows.find(row => row.entry?.entryId === selectedId) : undefined);
  let drag: { id: number; y: number; start: number; height: number } | undefined;

  function beginDrag(event: PointerEvent & { currentTarget: HTMLElement }) {
    if (event.button !== 0) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    const sheet = event.currentTarget.parentElement!;
    drag = { id: event.pointerId, y: event.clientY, start: sheetHeight, height: sheet.parentElement!.clientHeight };
  }

  function moveSheet(event: PointerEvent) {
    if (!drag || drag.id !== event.pointerId) return;
    sheetHeight = Math.max(32, Math.min(87, drag.start + (drag.y - event.clientY) * 100 / drag.height));
  }

  const byId = $derived(new Map(visible.map(point => [point.id, point])));
  const selected = $derived(byId.get(selectedId));
  const hovered = $derived(byId.get(activeId));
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
    if (!showConnections || !showMap) return undefined;
    if (!topicMode && links.length) return links.flatMap(({ sourceId, targetId }): Connection[] => {
      const a = byId.get(sourceId);
      const b = byId.get(targetId);
      return a && b && a.space === b.space ? [[a, b]] : [];
    });
    if (!useWorker) return projectedConnections(projected);
    return calculated?.points === projected ? calculated.pairs : [];
  });
  const calculating = $derived(showMap && showConnections && (topicMode || !links.length) && useWorker && calculated?.points !== projected);
  const plotReady = $derived(plotStatus === 'ready');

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

  function selectNode(id: string) {
    selectedId = id;

    onReveal(id);
  }

  function changeView() {
    batchMode = false;
    batchIds = [];
    if (!savingTopic) topicTargets = [];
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
    const targets = rows.flatMap((file) => file.entry && ids.has(file.entry.entryId) ? [file.entry] : []);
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
      topicTargets = [];
      batchMode = false;
      batchIds = [];
      topicNotice = targets.length === 1 ? 'Image topic updated.' : `Updated topics for ${targets.length} images.`;
      onTopicsChanged(edited, topic);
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

<div class="map-pane" role="figure" aria-label="Embedding graph" id="drive-map-sidebar" hidden={!showMap}>
  {#if mounted}
    <VectorPlot toggleableLegend bind:this={plot} bind:status={plotStatus}
      label={topicMode ? 'Interactive three-dimensional image topics graph' : 'Interactive three-dimensional file embedding graph'}
      points={visible} thumbnailClient={client} {showThumbnails} colorMode={pointColor} {autoRotate} {connections}
      hovering={!!hovered} activePoint={hovered ?? selected} activeNeighbors={hovered && hovered.id !== selectedId ? [] : neighbors}
      shown={showMap} {onHover} onSelect={selectNode}>
      {#if !plotReady}<p class="canvas-message" role="status">{plotStatus === 'unavailable' ? '3D rendering is unavailable in this browser.' : 'Starting 3D view…'}</p>{/if}
    </VectorPlot>
    <div class="map-controls" role="group" aria-label="Map controls">
      <select aria-label="View" bind:value={view} onchange={changeView} disabled={savingTopic}>
        <option value="embeddings">Embeddings</option>
        <option value="topics">Topics</option>
      </select>
      {#if !topicMode}
        <select aria-label="Color by" bind:value={colorMode}>
          {#each colorModes as mode (mode.id)}<option value={mode.id}>{mode.label}</option>{/each}
        </select>
      {:else}
        <button type="button" aria-pressed={batchMode} disabled={savingTopic || !!topicTargets.length}
          onclick={() => { batchMode = !batchMode; batchIds = []; if (batchMode) onBatch(); }}>Select images</button>
        {#if batchMode}<button type="button" disabled={!batchIds.length || !!topicTargets.length} onclick={editBatch}>Edit topics ({batchIds.length})</button>{/if}
      {/if}
      <span class="spacer"></span>
      <button class="icon-button" type="button" aria-label="Connections" aria-pressed={showConnections}
        aria-busy={calculating} disabled={!plotReady || !visible.length}
        title={topicMode ? 'Connections · Link images with the same primary topic' : 'Connections · Show text links and visual matches for the selected image'}
        onclick={() => { showConnections = !showConnections; }}><Icon name="network" size={17} /></button>
      <button class="icon-button" type="button" aria-label="Thumbnails" title="Thumbnails" aria-pressed={showThumbnails}
        disabled={!plotReady || !visible.length}
        onclick={() => { showThumbnails = !showThumbnails; }}><Icon name="image" size={17} /></button>
      <button class="icon-button" type="button" aria-label="Auto-rotate" title="Auto-rotate" aria-pressed={autoRotate}
        disabled={!plotReady || !visible.length}
        onclick={() => { autoRotate = !autoRotate; }}><Icon name="auto-rotate" size={17} /></button>
      <button class="icon-button" type="button" aria-label="Reset view" title="Reset view"
        disabled={!plotReady || !visible.length} onclick={() => plot?.reset()}><Icon name="refresh" size={17} /></button>
    </div>
    <div class="details">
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
    </div>
  {/if}
</div>
{#if selectedFile?.entry}
  {@const entry = selectedFile.entry}
  {@const folder = entry.kind === EntryKind.DIRECTORY}
  <section class="selection" class:expanded={sheetHeight > 60} aria-label="Selected file">
    <button class="grip" type="button" aria-label="Resize file preview"
      onpointerdown={beginDrag} onpointermove={moveSheet} onlostpointercapture={() => { drag = undefined; }}
      onclick={(event) => { if (!event.detail) sheetHeight = sheetHeight > 60 ? 52 : 82; }}></button>
    <header>{folder ? 'Folder' : 'File'} preview
      <button type="button" class="dismiss" aria-label="Dismiss selection" onclick={() => { selectedId = ''; sheetHeight = 52; }}><Icon name="close" size={16} /></button>
    </header>
    {#key entry.entryId}
      <Preview {entry} {client} load={client.content} onClose={() => { selectedId = ''; }}>
        {#snippet inlineDetails(size, pages)}
          <div class="preview-info">
            <h3>{entry.name}</h3>
            <p title={selectedFile.path}>{parentPath(selectedFile.path)}</p>
            {#if !folder}
              <p>{entry.name.includes('.') ? entry.name.split('.').pop()?.toUpperCase() : 'File'} · {pages ? pages + (pages === 1 ? ' page · ' : ' pages · ') : ''}{size}</p>
            {/if}
            {#if selected && showMap}
              {#if topicMode || selected.file.tags.length}<p>{spaceLabel(selected.file.position?.space)}{#if selected.file.tags.length} · {selected.file.tags.join(', ')}{/if}</p>{/if}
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
              {/if}
            {/if}
          </div>
          <div class="selection-actions">
            <button type="button" onclick={() => onOpen(entry)}><Icon name="open" size={15} />Open {folder ? 'folder' : 'file'}</button>
            {#if selected && showMap}
              <button type="button" disabled={!plotReady} onclick={() => plot?.focus(selected!)}>Focus point</button>
              {#if supportsImageTopic(selected.file) && !batchMode}
                <button type="button" disabled={!!topicTargets.length} onclick={() => editTopics([entry], selectedFile.imageTopic)}>Edit topic</button>
              {/if}
            {/if}
            <button type="button" aria-label="File actions" onclick={(event) => onMenu(entry, event.currentTarget)}>•••</button>
          </div>
        {/snippet}
      </Preview>
    {/key}
  </section>
{/if}

<style>
  .map-controls { display: flex; align-items: center; gap: .28rem; }
  .map-controls { z-index: 2; position: absolute; inset: .6rem .6rem auto; flex-wrap: wrap; }
  .spacer { flex: 1; }
  button, select {
    display: inline-flex; gap: .35rem; align-items: center; justify-content: center; min-height: 2rem; padding: .3rem .46rem;
    color: var(--drive-text); background: var(--drive-panel); border: 1px solid var(--drive-border); border-radius: .4rem; font-size: .79rem;
  }
  button[aria-pressed=true], .selection-actions button:first-child { background: var(--drive-selected); border-color: var(--drive-accent); color: var(--drive-accent-text); }
  button:hover:enabled { background: var(--drive-hover); }
  button:disabled { opacity: .5; }
  .details { z-index: 2; position: absolute; right: .9rem; bottom: .9rem; max-width: min(18rem, 90%); max-height: 60%; overflow: auto; border-radius: .65rem; background: var(--drive-panel); box-shadow: 0 .4rem 1.4rem var(--drive-shadow); }
  .details:empty { display: none; }
  .selection .dismiss { float: right; border: 0; padding: .2rem; min-height: 1rem; }
  .selection h3 { margin: 0; font-size: .92rem; }
  .selection p { margin: .35rem 0; font-size: .8rem; color: var(--drive-muted); }
  .canvas-message { position: absolute; inset: 45% 0 auto; text-align: center; }
  .map-pane { display: flex; order: -1; min-height: 0; min-width: 0; position: relative; border-radius: .6rem; border: 1px solid var(--drive-border); overflow: hidden; container-type: inline-size; }
  .map-pane[hidden], .grip { display: none; }
  .map-pane:has(~ .selection) { margin-right: .875rem; }
  .selection { position: relative; display: flex; flex-direction: column; min-width: 0; min-height: 0; border: 1px solid var(--drive-border); border-radius: .625rem; overflow: hidden; background: var(--drive-panel); }
  header { display: flex; align-items: center; justify-content: space-between; font-weight: 650; padding: .8rem 1rem; }
  .preview-info { padding: .9rem 1rem 0; max-height: 28%; overflow: auto; overflow-wrap: anywhere; }
  .selection .selection-actions { padding: 0 1rem 1rem; }
  .selection-actions button:not([aria-label]) { flex: 1; white-space: nowrap; }
  .selection .selection-actions button:first-child { background: var(--drive-accent); color: var(--drive-on-accent); }
  @container (min-width: 981px) {
    .map-pane:has(~ .selection) { margin-right: 0; }
    :global(.search-matches:not(.split)) .map-pane:has(~ .selection) { margin-right: .875rem; }
  }
  @container (max-width: 760px) {
    .map-pane:has(~ .selection) { margin-right: 0; }
    .map-pane { order: 0; }
    .selection:not(.expanded) { --preview-pager: none; }
    .selection { z-index: 4; margin-top: -.5rem; border-radius: 1rem 1rem 0 0; box-shadow: 0 -4px 16px #163c561a; }
    .grip { display: grid; position: absolute; align-self: center; min-height: 1.5rem; width: 7rem; border: none; background: transparent; touch-action: none; cursor: ns-resize; }
    .grip::before { content: ''; width: 2.4rem; height: .25rem; border-radius: 1rem; background: var(--drive-border); }
    header { padding: .85rem .8rem .35rem; }
    .preview-info { padding: .6rem .8rem 0; }
    .selection .selection-actions { padding: 0 .8rem .65rem; }
  }
  .selection-actions { display: flex; flex-wrap: wrap; gap: 0.4rem; margin-top: 0.5rem; }
  .topic-editor { padding: 0.4rem 0.75rem; }
  .topic-status, .topic-editor p { margin: 0.2rem 0.75rem; color: var(--drive-muted); font-size: 0.8rem; }
  .topic-editor { display: grid; gap: 0.3rem; background: var(--drive-bg); border-block: 1px solid var(--drive-border); }
  .topic-editor label { display: grid; gap: 0.2rem; font-size: 0.8rem; }
  .topic-editor p { margin-inline: 0; overflow-wrap: anywhere; }
  .topic-editor input { min-width: 0; padding: 0.4rem; border: 1px solid var(--drive-border); border-radius: 0.4rem; background: var(--drive-surface); color: var(--drive-text); }
  ul { margin: 0; padding: 0; list-style: none; }
  .related-images { display: flex; flex-wrap: wrap; gap: 0.3rem; margin-top: 0.4rem; }
  .related-images button { min-height: 1.65rem; }
  .map-controls select { field-sizing: content; font-size: .75rem; min-height: 1.9rem; }
  @container (max-width: 440px) {
    .map-controls { gap: .25rem; inset-inline: .5rem; }
    .map-controls :is(button,select) { padding-inline: .3rem; }
    .map-controls select { max-width: 6rem; }
  }
  @container (max-width: 370px) {
    .map-controls { gap: .15rem; inset: .35rem .35rem auto; }
    .map-controls :is(button,select) { font-size: .72rem; padding: .2rem; }
  }
</style>
