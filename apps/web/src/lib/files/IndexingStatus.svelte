<script lang="ts">
  import type { GetIndexingStatusResponse } from '../gen/arcdos/search/v1/search_pb';
  import { rpcOptions, type FileClient } from './client';

  const activePollMs = 2_000;
  const idlePollMs = 30_000;

  let { client, onSettled, busy = $bindable(false) }: {
    client: FileClient; onSettled?: () => void; busy?: boolean;
  } = $props();
  let snapshot = $state.raw<GetIndexingStatusResponse | null>(null);
  let unavailable = $state(false);

  const display = $derived.by(() => {
    if (unavailable) return { text: 'Indexing status unavailable', active: false, value: undefined };
    if (!snapshot) return { text: 'Checking indexing…', active: true, value: undefined };
    if (snapshot.scanning) return { text: 'Scanning files…', active: true, value: undefined };
    if (snapshot.retrying) return { text: 'Waiting to retry indexing…', active: true, value: undefined };
    if (snapshot.pendingItems > 0n) {
      const total = snapshot.totalItems;
      const completed = snapshot.completedItems > total ? total : snapshot.completedItems;
      return {
        text: total > 0n
          ? `Indexing ${completed.toLocaleString()} of ${total.toLocaleString()} items`
          : 'Indexing files…',
        active: true,
        value: total > 0n ? Number(completed * 10000n / total) / 100 : undefined
      };
    }
    if (snapshot.semanticActive) return { text: 'Updating semantic index…', active: true, value: undefined };
    return { text: 'Index up to date', active: false, value: undefined };
  });

  $effect(() => { busy = snapshot !== null && display.active; });

  $effect(() => {
    const activeClient = client;
    let stopped = false;
    let timer: number | undefined;
    let currentRequest: AbortController | undefined;
    snapshot = null;
    unavailable = false;

    async function refresh() {
      if (stopped || document.hidden) return;
      const request = new AbortController();
      currentRequest = request;
      try {
        const response = await activeClient.search.getIndexingStatus({}, rpcOptions(request.signal));
        if (stopped || request.signal.aborted) return;
        const previous = snapshot;
        snapshot = response;
        unavailable = false;
        if (previous && !response.scanning && !response.retrying && response.pendingItems === 0n &&
            (previous.scanning || previous.retrying || previous.pendingItems > 0n ||
             previous.completedItems !== response.completedItems)) onSettled?.();
      } catch {
        if (!stopped && !request.signal.aborted) unavailable = true;
      } finally {
        if (currentRequest === request) {
          currentRequest = undefined;
          if (!stopped && !document.hidden) {
            const delay = display.active ? activePollMs : idlePollMs;
            timer = window.setTimeout(() => { void refresh(); }, delay);
          }
        }
      }
    }

    function visibilityChanged() {
      window.clearTimeout(timer);
      currentRequest?.abort();
      if (!document.hidden) void refresh();
    }

    document.addEventListener('visibilitychange', visibilityChanged);
    void refresh();
    return () => {
      stopped = true;
      window.clearTimeout(timer);
      currentRequest?.abort();
      document.removeEventListener('visibilitychange', visibilityChanged);
    };
  });
</script>

<div class="indexing-status" role="status" aria-live="polite" aria-atomic="true">
  <span title={display.text}>{display.text}</span>
  {#if display.active}
    {#if display.value !== undefined}
      <progress aria-label="Indexing progress" max="100" value={display.value}></progress>
    {:else}
      <progress aria-label="Indexing progress" max="100"></progress>
    {/if}
  {/if}
</div>

<style>
  .indexing-status { display: grid; gap: 0.18rem; width: 17rem; max-width: 100%; min-width: 0; }
  span { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  progress { display: block; width: 100%; height: 0.3rem; accent-color: var(--drive-accent); }
</style>
