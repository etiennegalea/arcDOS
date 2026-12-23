<script lang="ts">
  import { FaceWorkerStatus, type GetIndexingStatusResponse } from '../gen/arcdos/search/v1/search_pb';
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

  const faces = $derived(unavailable ? undefined : snapshot?.faceScanning);
  const faceActive = $derived(!!faces && (faces.active || faces.pendingFiles > 0n || faces.failedFiles > 0n
    || faces.workerStatus === FaceWorkerStatus.CHECKING || faces.workerStatus === FaceWorkerStatus.UNAVAILABLE
    || (faces.workerStatus === FaceWorkerStatus.READY && !faces.countsReady)));
  const faceWorker = $derived.by(() => {
    switch (faces?.workerStatus) {
      case FaceWorkerStatus.NOT_CONFIGURED: return 'Not configured';
      case FaceWorkerStatus.CHECKING: return 'Connecting…';
      case FaceWorkerStatus.READY: return faces.active ? 'Scanning' : 'Ready';
      case FaceWorkerStatus.UNAVAILABLE: return 'Unavailable · retrying';
      case FaceWorkerStatus.MODELS_UNAVAILABLE: return 'Models unavailable or disabled';
      default: return 'Unknown';
    }
  });
  const faceTotal = $derived(faces ? faces.processedFiles + faces.pendingFiles + faces.failedFiles : 0n);
  const faceExclusions = $derived.by(() => {
    if (!faces) return [];
    const sizeReason = faces.maxFileBytes > 0n
      ? `at or above ${(Number(faces.maxFileBytes) / 1_000_000).toLocaleString()} MB`
      : 'over size limit';
    return [
      [faces.unsupportedFiles, 'unsupported'],
      [faces.oversizedFiles, sizeReason],
      [faces.emptyFiles, 'empty'],
      [faces.pausedFiles, 'paused']
    ].flatMap(([count, label]) => count === 0n ? [] : [`${count.toLocaleString()} ${label}`]);
  });
  const pollingActive = $derived(display.active || faceActive);
  const nativeText = $derived(faces && display.text === 'Index up to date' ? 'Content index up to date' : display.text);

  $effect(() => { busy = snapshot !== null && pollingActive; });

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
        const faceChanged = previous?.faceScanning?.countsReady && response.faceScanning?.countsReady
          && (previous.faceScanning.processedFiles !== response.faceScanning.processedFiles
            || previous.faceScanning.detectedFaces !== response.faceScanning.detectedFaces);
        if (faceChanged || (previous && !response.scanning && !response.retrying && response.pendingItems === 0n &&
            (previous.scanning || previous.retrying || previous.pendingItems > 0n ||
             previous.completedItems !== response.completedItems))) onSettled?.();
      } catch {
        if (!stopped && !request.signal.aborted) unavailable = true;
      } finally {
        if (currentRequest === request) {
          currentRequest = undefined;
          if (!stopped && !document.hidden) {
            const delay = pollingActive ? activePollMs : idlePollMs;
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
  <span class="native-status" title={nativeText}>{nativeText}</span>
  {#if display.active}
    {#if display.value !== undefined}
      <progress aria-label="Indexing progress" max="100" value={display.value}></progress>
    {:else}
      <progress aria-label="Indexing progress" max="100"></progress>
    {/if}
  {/if}
  {#if faces}
    <span class="face-worker">Face worker: {faceWorker}</span>
    {#if faces.countsReady}
      <span>{faceTotal.toLocaleString()} eligible {faceTotal === 1n ? 'file' : 'files'} · Open only</span>
      <div class="face-counts" aria-label="Face scanning counts">
        <span>{faces.processedFiles.toLocaleString()} processed</span>
        <span>{faces.pendingFiles.toLocaleString()} pending</span>
        <span class:failed={faces.failedFiles > 0n}>{faces.failedFiles.toLocaleString()} failed</span>
        <span>{faces.detectedFaces.toLocaleString()} faces</span>
      </div>
      {#if faceExclusions.length}
        <span class="face-exclusions">Skipped: {faceExclusions.join(' · ')}</span>
      {/if}
      {#if faceTotal > 0n && (faces.pendingFiles > 0n || faces.failedFiles > 0n)}
        <progress aria-label="Face scanning progress" max="100"
          value={Number(faces.processedFiles * 10000n / faceTotal) / 100}></progress>
      {/if}
    {:else if faces.workerStatus === FaceWorkerStatus.READY || faces.workerStatus === FaceWorkerStatus.CHECKING}
      <span>Checking face counts…</span>
    {/if}
  {/if}
</div>

<style>
  .indexing-status { display: grid; gap: 0.18rem; width: 17rem; max-width: 100%; min-width: 0; }
  .native-status { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .face-worker { overflow-wrap: anywhere; }
  .face-exclusions { line-height: 1.35; }
  .face-counts { display: flex; flex-wrap: wrap; column-gap: 0.6rem; row-gap: 0.15rem; font-variant-numeric: tabular-nums; }
  .face-counts span { white-space: nowrap; }
  .failed { color: var(--drive-error); }
  progress { display: block; width: 100%; height: 0.3rem; accent-color: var(--drive-accent); }
</style>
