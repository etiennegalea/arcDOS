<script lang="ts">
  import type { MessageInitShape } from '@bufbuild/protobuf';
  import { onMount, tick, untrack } from 'svelte';
  import { SvelteDate } from 'svelte/reactivity';
  import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { SearchFiltersSchema, SearchHit, SearchLink } from '../gen/arcdos/search/v1/search_pb';
  import { fileError, rpcOptions, type FileClient } from './client';
  import EntryMenu, { type EntryAction, type EntryMenuTarget } from './EntryMenu.svelte';
  import SearchGraph from './SearchGraph.svelte';
  import Icon from './Icon.svelte';
  import MobileOptions from './MobileOptions.svelte';
  import { searchableFileTypes } from './file-types';

  let { client, folderId, semanticEnabled = $bindable(true), busy = $bindable(false), openWithOneClick,
    allowChanges, allowVisibilityChanges, onAction, onOpen, onClose, onOpenMap }: {
    client: FileClient;
    folderId: string;
    semanticEnabled?: boolean;
    busy?: boolean;
    openWithOneClick?: boolean;
    allowChanges: boolean;
    allowVisibilityChanges: boolean;
    onAction: (action: EntryAction, entry: Entry) => void;
    onOpen: (entry: Entry) => void;
    onClose: () => void;
    onOpenMap: () => void;
  } = $props();

  const categories = [
    { id: 'all', label: 'All types', extensions: [] },
    { id: 'folders', label: 'Folders', extensions: [] },
    { id: 'files', label: 'Files', extensions: [] },
    ...searchableFileTypes
  ] as const;

  let modal: HTMLDialogElement;
  let searchInput: HTMLInputElement;
  let pressedBackdrop = false;
  let results: HTMLOListElement | undefined = $state();
  let links = $state.raw<SearchLink[]>([]);
  let hoveredId = $state('');
  let focusedId = $state('');
  const activeId = $derived(hoveredId || focusedId);
  let query = $state('');
  let entryMenu = $state.raw<EntryMenuTarget>();
  let withinFolder = $state(false);
  let category = $state<(typeof categories)[number]>(categories[0]);
  let exactTags = $state('');
  let customExtensions = $state('');
  let modifiedFrom = $state('');
  let modifiedThrough = $state('');
  let searchVersion = $state(0);
  let hits = $state.raw<SearchHit[]>([]);
  let hasMore = $state(false);
  let searching = $state(false);
  let error = $state('');
  let editing = $state.raw<SearchHit | null>(null);
  let tagInput = $state('');
  let tagInputElement = $state<HTMLTextAreaElement>();
  let saving = $state(false);
  let tagError = $state('');
  let tagRequest: AbortController | undefined;
  let tagButton: HTMLButtonElement | undefined;

  $effect(() => { busy = searching || saving; });

  const term = $derived(query.trim());
  const tags = $derived(tagLines(exactTags));
  const requestedExtensions = $derived(category.id === 'folders' ? [] : [...new Set(
    customExtensions.toLowerCase().split(/[\s,]+/).filter(Boolean).map((value) => value.replace(/^\./, ''))
  )]);
  const extensions = $derived(category.extensions.length
    ? category.extensions.filter((value) => !requestedExtensions.length || requestedExtensions.includes(value))
    : requestedExtensions);
  const filterError = $derived.by(() => {
    if (tags.length > 24 || tags.some((tag) => [...tag].length > 48)) return 'Use up to 24 tags of 48 characters each.';
    if (requestedExtensions.length > 40 || requestedExtensions.some((value) => !/^[a-z0-9]{1,24}$/.test(value))) {
      return 'Use up to 40 extensions made of letters or numbers.';
    }
    if (requestedExtensions.length && !extensions.length) return 'These extensions are outside the selected file type.';
    if (modifiedFrom && modifiedThrough && modifiedFrom > modifiedThrough) return 'The start date must be on or before the end date.';
    return '';
  });
  const filtered = $derived(Boolean(withinFolder || category.id !== 'all' || tags.length || requestedExtensions.length || modifiedFrom || modifiedThrough));
  const filtersId = $props.id();
  const matchFormat = new Intl.NumberFormat(undefined, { style: 'percent' });

  onMount(() => {
    modal.showModal();
    searchInput.focus();
    return () => modal.close();
  });

  $effect(() => {
    void searchVersion;
    const activeClient = client;
    const activeQuery = term;
    const useSemantic = semanticEnabled;
    const activeFilters: MessageInitShape<typeof SearchFiltersSchema> | undefined = filtered ? {
      folderId: withinFolder ? folderId : '',
      kind: category.id === 'folders' ? EntryKind.DIRECTORY : category.id === 'all' ? EntryKind.UNSPECIFIED : EntryKind.FILE,
      extensions,
      tags,
      modifiedFromSeconds: dateBoundary(modifiedFrom),
      modifiedBeforeSeconds: dateBoundary(modifiedThrough, 1)
    } : undefined;
    const ready = Boolean((activeQuery || activeFilters) && !filterError);
    hits = [];
    links = [];
    hoveredId = focusedId = '';
    hasMore = false;
    searching = ready;
    error = '';
    editing = null;
    entryMenu = undefined;
    saving = false;
    if (!ready) return;
    const request = new AbortController();
    const timer = window.setTimeout(() => {
      void load(activeClient, activeQuery, useSemantic, activeFilters, request.signal);
    }, 225);
    return () => {
      window.clearTimeout(timer);
      request.abort();
      tagRequest?.abort();
    };
  });

  function tagLines(value: string) {
    return [...new Set(value.split('\n').map((tag) => tag.trim()).filter(Boolean))];
  }

  function dateBoundary(value: string, days = 0): bigint | undefined {
    if (!value) return undefined;
    return untrack(() => {
      const date = new SvelteDate(`${value}T00:00:00`);
      if (!Number.isFinite(date.getTime())) return undefined;
      date.setDate(date.getDate() + days);
      return BigInt(date.getTime() / 1000);
    });
  }

  function clearSearch() {
    query = exactTags = customExtensions = modifiedFrom = modifiedThrough = '';
    withinFolder = false;
    category = categories[0];
    searchInput.focus();
  }

  function navigateResults(event: KeyboardEvent) {
    if (event.defaultPrevented || entryMenu) return;
    if (event.key === 'Escape') {
      if (modal.querySelector(':popover-open')) return;
      event.preventDefault();
      closeSearch();
      return;
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    const buttons = [...(results?.querySelectorAll<HTMLButtonElement>('.hit-open') ?? [])];
    if (!buttons.length) return;
    const target = event.target;
    const index = buttons.findIndex((button) => button === target);
    if (target !== searchInput && index < 0) return;
    if (index < 0 && event.key === 'ArrowUp') return;
    event.preventDefault();
    const next = index + (event.key === 'ArrowDown' ? 1 : -1);
    if (next < 0) searchInput.focus();
    else buttons[next]?.focus();
  }

  function closeSearch() {
    modal.close();
  }

  function isBackdrop(event: MouseEvent) {
    if (event.target !== modal) return false;
    const bounds = modal.getBoundingClientRect();
    return event.clientX < bounds.left || event.clientX >= bounds.right
      || event.clientY < bounds.top || event.clientY >= bounds.bottom;
  }

  function openHit(entry: Entry) {
    modal.close();
    onOpen(entry);
  }

  function contextMenu(entry: Entry, event: MouseEvent & { currentTarget: HTMLLIElement }) {
    const anchor = event.currentTarget.querySelector<HTMLButtonElement>('.hit-open');
    if (!anchor) return;
    event.preventDefault();
    entryMenu = { entry, anchor, point: { x: event.clientX, y: event.clientY } };
  }

  function contextMenuKey(entry: Entry, event: KeyboardEvent & { currentTarget: HTMLButtonElement }) {
    if (event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) {
      event.preventDefault();
      entryMenu = { entry, anchor: event.currentTarget };
    }
  }

  async function load(activeClient: FileClient, term: string, useSemantic: boolean, filters: MessageInitShape<typeof SearchFiltersSchema> | undefined, signal: AbortSignal) {
    try {
      const response = await activeClient.search.searchFiles({ query: term, semanticEnabled: useSemantic, filters }, rpcOptions(signal));
      if (signal.aborted) return;
      links = response.links;
      hits = response.hits.filter((hit) => hit.entry?.entryId && !hit.entry.trashed);
      hasMore = response.hasMore;
    } catch (failure) {
      if (!signal.aborted) error = fileError(failure);
    } finally {
      if (!signal.aborted) searching = false;
    }
  }

  async function editTags(hit: SearchHit, button: HTMLButtonElement) {
    editing = hit;
    tagButton = button;
    tagInput = hit.tags.join('\n');
    tagError = '';
    await tick();
    tagInputElement?.focus();
  }

  async function closeEditor() {
    editing = null;
    await tick();
    tagButton?.focus();
  }

  async function saveTags(event: SubmitEvent) {
    event.preventDefault();
    const entry = editing?.entry;
    if (!entry || saving) return;
    const nextTags = tagLines(tagInput);
    if (nextTags.length > 24 || nextTags.some((tag) => [...tag].length > 48)) {
      tagError = 'Use up to 24 tags of 48 characters each.';
      return;
    }

    const request = new AbortController();
    tagRequest = request;
    saving = true;
    tagError = '';
    try {
      const response = await client.search.setTags({
        entryId: entry.entryId, expectedRevision: entry.revision, tags: nextTags
      }, rpcOptions(request.signal));
      if (request.signal.aborted) return;
      await closeEditor();
      if (tags.every((tag) => response.tags.includes(tag))) {
        hits = hits.map((hit) => hit.entry?.entryId === entry.entryId ? { ...hit, tags: response.tags } : hit);
      } else {
        searchInput.focus();
        searchVersion += 1;
      }
    } catch (failure) {
      if (!request.signal.aborted) tagError = fileError(failure);
    } finally {
      if (!request.signal.aborted) saving = false;
    }
  }
  function revealMatch(id: string) {
    if (!results || !id) return;
    const row = Array.from(results.children).find((element) => element.getAttribute('data-entry-id') === id);
    if (!row) return;
    const listBounds = results.getBoundingClientRect();
    const rowBounds = row.getBoundingClientRect();
    if (rowBounds.top < listBounds.top || rowBounds.height > results.clientHeight) {
      results.scrollTop += rowBounds.top - listBounds.top;
    } else if (rowBounds.bottom > listBounds.bottom) {
      results.scrollTop += rowBounds.bottom - listBounds.bottom;
    }
  }
</script>

<dialog class="drive-search-dialog" class:searching bind:this={modal} aria-labelledby="search-title" closedby="any" onclose={onClose}
  onpointerdown={(event) => { pressedBackdrop = !('closedBy' in HTMLDialogElement.prototype) && isBackdrop(event); }}
  onclick={(event) => { if (pressedBackdrop && isBackdrop(event)) closeSearch(); }}
  onkeydown={navigateResults}>
  <div class="search-shell">
    <header class="search-controls">
      <div class="search-heading">
        <h2 id="search-title">Search workspace</h2>
        <div class="search-heading-actions">
          <button class="search-map" type="button" aria-haspopup="dialog" onclick={() => { modal.close(); onOpenMap(); }}>
            <Icon name="network" size={16} /> File map
          </button>
          <button class="search-close" type="button" aria-label="Close search" onclick={closeSearch}><Icon name="close" /></button>
        </div>
      </div>
      <div class="search-toolbar">
        <div class="search-query">
          <Icon name="search" size={19} />
          <input type="search" bind:this={searchInput} bind:value={query} aria-label="Search files"
            placeholder="Search files and folders" maxlength="256" />
          {#if filtered || query}
            <button class="search-clear" type="button" aria-label="Clear search" title="Clear search" onclick={clearSearch}>
              <Icon name="close" size={16} />
            </button>
          {/if}
        </div>
        <button class="search-map filter-toggle" class:filter-active={filtered} type="button"
          aria-label="Search filters" popovertarget={filtersId}>
          <Icon name="filter" size={16} /> Filters
        </button>
        <button type="button" class="drive-semantic-toggle" aria-label="Semantic search"
          aria-pressed={semanticEnabled}
          title={semanticEnabled ? 'Semantic search on. Switch to keyword-only search.' : 'Semantic search off. Include related concepts.'}
          onclick={() => { semanticEnabled = !semanticEnabled; }}>
          <Icon name="sparkles" size={17} />
        </button>
      </div>
      <MobileOptions id={filtersId} label="Search filters" always showTrigger={false}>
        {#if folderId}
          <div class="search-options" role="group" aria-label="Search scope">
            <button type="button" aria-pressed={!withinFolder} onclick={() => { withinFolder = false; }}>Everywhere</button>
            <button type="button" aria-pressed={withinFolder} onclick={() => { withinFolder = true; }}>This folder</button>
          </div>
        {/if}
        <div class="search-options" role="group" aria-label="File type">
          {#each categories as option (option.id)}
            <button class="type-{option.id}" type="button" aria-pressed={category.id === option.id}
              onclick={() => { category = option; }}>{option.label}</button>
          {/each}
        </div>
        <div class="search-custom">
          <label>
            <span>Exact tags <small>(one per line)</small></span>
            <textarea rows="2" maxlength="1200" bind:value={exactTags}></textarea>
          </label>
          {#if category.id !== 'folders'}
            <label>
              File extensions
              <input type="text" placeholder="pdf, docx" maxlength="300" bind:value={customExtensions} />
            </label>
          {/if}
          <label>Modified from <input type="date" bind:value={modifiedFrom} /></label>
          <label>Modified through <input type="date" bind:value={modifiedThrough} /></label>
        </div>
      </MobileOptions>
    </header>

    <div class="search-body" aria-busy={searching}>
      {#if filterError}
        <p class="drive-gate-error" role="alert">{filterError}</p>
      {:else if searching}
        <p role="status">Searching shared files…</p>
      {:else if error}
        <p class="drive-gate-error" role="alert">{error}</p>
      {:else if !term && !filtered}
        <p>Enter a search term or choose a filter.</p>
      {:else if !hits.length}
        <p role="status">No matching files or folders.</p>
      {:else}
        {@const hasGraph = hits.some((hit) => hit.position)}
        <div class="search-matches" class:with-map={hasGraph}>
          <ol aria-label="Search matches" bind:this={results}>
            {#each hits as hit (hit.entry?.entryId)}
              {#if hit.entry}
                {@const entry = hit.entry}
                {@const singleClick = openWithOneClick ?? false}
                <li data-entry-id={entry.entryId} class:highlighted={activeId === entry.entryId}
                  onpointerenter={() => { hoveredId = entry.entryId; }} onpointerleave={() => { hoveredId = ''; }}
                  onfocusin={() => { focusedId = entry.entryId; }} onfocusout={() => { focusedId = ''; }}
                  oncontextmenu={(event) => contextMenu(entry, event)}>
                  <div class="hit">
                    <button class="hit-open" type="button" aria-label={entry.name} aria-haspopup="menu"
                      onclick={(event) => { if (event.detail === 0 || (singleClick && event.detail === 1)) openHit(entry); }}
                      ondblclick={singleClick ? undefined : () => openHit(entry)}
                      onkeydown={(event) => contextMenuKey(entry, event)}>
                      <span class="hit-icon">
                        <Icon name={entry.kind === EntryKind.DIRECTORY ? 'folder' : 'file'} size={20} />
                        {#if semanticEnabled && hit.semanticDistance !== undefined && Number.isFinite(hit.semanticDistance)}
                          <span class="hit-score" title="Semantic similarity"><Icon name="sparkles" size={11} />{matchFormat.format(Math.max(0, Math.min(1, 1 - hit.semanticDistance)))}</span>
                        {/if}
                      </span>
                      <span class="hit-details">
                        <strong>{entry.name}</strong>
                        <span class="hit-path">{hit.path}</span>
                        {#if hit.tags.length}<span class="hit-tags"><strong>Tags</strong> {hit.tags.join(' · ')}</span>{/if}
                      </span>
                    </button>
                    <button class="hit-edit" type="button" aria-label={`Edit tags for ${entry.name}`}
                      aria-expanded={editing?.entry?.entryId === entry.entryId} disabled={saving}
                      onclick={(event) => editTags(hit, event.currentTarget)}>Edit tags</button>
                  </div>
                  {#if editing?.entry?.entryId === entry.entryId}
                    <form onsubmit={saveTags}>
                      <label for="search-tags">Tags for {entry.name}</label>
                      <textarea id="search-tags" rows="3" maxlength="2400" bind:this={tagInputElement}
                        bind:value={tagInput} disabled={saving} aria-describedby="search-tags-help"></textarea>
                      <small id="search-tags-help">Enter one tag per line. Clear all lines to remove every tag.</small>
                      {#if tagError}<p class="drive-gate-error" role="alert">{tagError}</p>{/if}
                      <div class="drive-dialog-actions">
                        <button type="button" onclick={closeEditor} disabled={saving}>Cancel</button>
                        <button type="submit" class="drive-primary" disabled={saving}>{saving ? 'Saving…' : 'Save tags'}</button>
                      </div>
                    </form>
                  {/if}
                </li>
              {/if}
            {/each}
          </ol>
          {#if hasGraph}
            <SearchGraph {hits} {links} {activeId} thumbnailClient={client} onOpen={openHit}
              onHover={(id) => { hoveredId = id; revealMatch(id); }} />
          {/if}
        </div>
      {/if}
    </div>
    <footer class="search-footer">
      <span><kbd>↑</kbd> <kbd>↓</kbd> Navigate</span>
      <span><kbd>Enter</kbd> Open</span>
      <span><kbd>Esc</kbd> Close</span>
      {#if !searching && !error && !filterError && (term || filtered)}
        <span class="match-count" role="status">{hits.length.toLocaleString()} {hits.length === 1 ? 'match' : 'matches'}{hasMore ? ' shown' : ''}</span>
      {/if}
    </footer>
  </div>
  {#if entryMenu}
    {#key entryMenu}
      <EntryMenu target={entryMenu} {allowChanges} {allowVisibilityChanges} onDismiss={() => { entryMenu = undefined; }}
        onAction={(action, entry) => { modal.close(); onAction(action, entry); }} />
    {/key}
  {/if}
</dialog>

<style>
  .search-shell { display: flex; flex-direction: column; min-height: 100%; max-height: 100%; }
  .search-controls { display: grid; grid-template-columns: minmax(0, 1fr); flex: none; max-height: 53%; gap: 0.62rem; padding: 1rem 1rem 0.65rem; overflow: auto; border-bottom: 1px solid var(--drive-border); }
  .search-heading, .search-toolbar, .search-query { display: flex; align-items: center; gap: 0.65rem; }
  .search-heading { justify-content: space-between; }
  .search-toolbar { gap: 0.4rem; }
  .filter-toggle { height: 2rem; }
  .filter-toggle.filter-active { border-color: var(--drive-accent); background: var(--drive-selected); }
  .search-heading-actions, .search-map { display: flex; flex: none; align-items: center; gap: 0.35rem; }
  .search-map { min-height: 2rem; padding: 0.25rem 0.45rem; border: 1px solid var(--drive-border); border-radius: 0.4rem; background: var(--drive-surface); color: var(--drive-text); font-size: 0.8rem; }
  .search-map:hover { background: var(--drive-hover); }
  h2 { margin: 0; font-size: 1.05rem; font-weight: 680; }
  .search-close, .search-clear {
    padding: 0.28rem 0.45rem;
    border: 0;
    border-radius: 0.35rem;
    background: transparent;
    color: var(--drive-muted);
  }
  .search-close { display: grid; min-width: 2rem; min-height: 2rem; place-items: center; }
  .search-close:hover, .search-clear:hover { background: var(--drive-hover); color: var(--drive-text); }
  .search-query {
    flex: 1;
    min-width: 0;
    padding: 0.38rem 0.48rem 0.38rem 0.68rem;
    border: 1px solid var(--drive-border);
    border-radius: 0.55rem;
    background: var(--drive-bg);
    color: var(--drive-accent);
  }
  .search-query:has(input:focus-visible) { outline: 1px solid var(--drive-accent); }
  .search-query > :global(svg) { flex: none; }
  .search-query input {
    min-width: 0;
    flex: 1;
    min-width: 0;
    padding-block: 0.28rem;
    border: 0;
    outline: none;
    outline-offset: 0;
    background: transparent;
    color: var(--drive-text);
    font: inherit;
    font-size: 1rem;
  }
  .search-query input:focus-visible { outline: none; }
  .search-query input::-webkit-search-cancel-button { display: none; }
  .search-clear { display: grid; flex: none; place-items: center; padding: 0.25rem; }
  .search-options { display: flex; flex-wrap: wrap; gap: 0.32rem; }
  .search-options button {
    display: inline-flex;
    align-items: center;
    gap: 0.34rem;
    min-height: 1.85rem;
    padding: 0.18rem 0.6rem;
    border: 1px solid var(--drive-border);
    border-radius: 1rem;
    background: var(--drive-panel);
    color: var(--drive-muted);
    font-size: 0.78rem;
  }
  .search-options button:hover { background: var(--drive-hover); color: var(--drive-text); }
  .search-options button[aria-pressed='true'] {
    border-color: var(--drive-accent);
    background: var(--drive-selected);
    color: var(--drive-accent-text);
  }
  .search-options button[class^='type-']::before {
    width: 0.38rem;
    height: 0.38rem;
    border-radius: 50%;
    background: var(--type-color, var(--drive-muted));
    content: '';
  }
  .search-options .type-all::before, .search-options .type-files::before { content: none; }
  .type-folders { --type-color: var(--drive-image); }
  .type-documents { --type-color: var(--drive-star); }
  .type-images { --type-color: light-dark(#994a82, #e99cc5); }
  .type-audio { --type-color: light-dark(#7356ad, #bba8f8); }
  .type-video { --type-color: var(--drive-error); }
  .type-code { --type-color: var(--drive-accent); }
  .search-custom { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 0.55rem; padding: 0.4rem 0.15rem; }
  .search-custom label { display: grid; align-content: start; gap: 0.24rem; min-width: 0; font-size: 0.78rem; }
  .search-custom small { color: var(--drive-muted); }
  .search-custom :is(input, textarea) { box-sizing: border-box; width: 100%; min-width: 0; }
  .search-body { display: flex; flex: 1; flex-direction: column; min-height: 0; padding: 0.65rem 0.65rem 0.85rem; }
  .search-body > p { margin: 0.38rem 0.4rem 0.65rem; color: var(--drive-muted); }
  .search-body > .drive-gate-error { color: var(--drive-error); }
  .search-matches { display: grid; flex: 1; min-height: 0; grid-template: minmax(0, 1fr) / minmax(0, 1fr); }
  .search-matches.with-map { grid-template-columns: minmax(0, 3fr) minmax(0, 2fr); gap: 0.65rem; }
  ol { min-height: 0; margin: 0; padding: 0; overflow: auto; overscroll-behavior: contain; list-style: none; }
  li { border: 1px solid transparent; border-radius: 0.5rem; }
  li:hover, li:focus-within { border-color: var(--drive-border); background: var(--drive-hover); }
  li.highlighted { border-color: var(--drive-accent); background: var(--drive-selected); }
  .hit { display: grid; grid-template-columns: minmax(0, 1fr) auto; align-items: center; position: relative; }
  .hit-open, .hit-edit { border: 0; border-radius: 0.4rem; background: transparent; color: var(--drive-text); text-align: left; }
  .hit-open { display: flex; align-items: center; gap: 0.94rem; min-height: 4.625rem; padding: 0.55rem 0.75rem; font-size: 1rem; }
  .hit-open::after { content: ''; position: absolute; inset: -1px; }
  .hit-icon { display: grid; flex: none; width: 2.75rem; justify-items: center; gap: 0.3rem; color: var(--drive-accent); }
  .hit-score { display: flex; align-items: start; font-size: 0.75rem; font-weight: 600; }
  .hit-score :global(svg) { margin-top: -0.2rem; }
  .hit-details { display: grid; gap: 0.35rem; min-width: 0; overflow-wrap: anywhere; }
  .hit-path, .hit-tags { color: var(--drive-muted); font-size: 0.82rem; }
  .hit-edit { position: relative; padding: 0.5rem; margin-right: 0.25rem; color: var(--drive-accent-text); font-size: 0.82rem; }
  .hit-edit:hover:enabled { background: var(--drive-hover); }
  form { display: grid; gap: 0.35rem; max-width: 25rem; margin: 0.65rem 0 0 1.85rem; }
  form label { font-weight: 650; overflow-wrap: anywhere; }
  form small { color: var(--drive-muted); }
  textarea, .search-custom input {
    box-sizing: border-box;
    width: 100%;
    padding: 0.4rem;
    border: 1px solid var(--drive-border);
    border-radius: 0.42rem;
    background: var(--drive-bg);
    color: var(--drive-text);
    font: inherit;
  }
  .search-footer {
    display: flex;
    flex: none;
    flex-wrap: wrap;
    gap: 0.35rem 0.8rem;
    padding: 0.55rem 1rem;
    border-top: 1px solid var(--drive-border);
    color: var(--drive-muted);
    font-size: 0.72rem;
  }
  .match-count { margin-inline-start: auto; }

  .search-footer kbd { padding: 0.04rem 0.25rem; border: 1px solid var(--drive-border); border-radius: 0.2rem; }

  @media (max-width: 760px) {
    .search-matches.with-map { grid-template: minmax(0, 3fr) minmax(0, 2fr) / minmax(0, 1fr); }
  }
  @media (max-width: 630px) {
    .search-footer > :not(.match-count) { display: none; }
  }
</style>
