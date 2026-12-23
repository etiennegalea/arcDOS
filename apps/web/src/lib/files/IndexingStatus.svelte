<script lang="ts">
  import { CaptionWorkerStatus, FaceWorkerStatus, type GetIndexingStatusResponse } from '../gen/arcdos/search/v1/search_pb';
  import { rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';

  const activePollMs = 2_000;
  const idlePollMs = 30_000;

  let { client, vaultUnlocked, onSettled, busy = $bindable(false) }: {
    client: FileClient; vaultUnlocked: boolean; onSettled?: () => void; busy?: boolean;
  } = $props();
  let snapshot = $state.raw<GetIndexingStatusResponse | null>(null);
  let unavailable = $state(false);
  let trigger: HTMLButtonElement;
  let details: HTMLElement;
  let expanded = $state(false);
  let pinned = false;
  let hoverTimer: ReturnType<typeof setTimeout>;
  const detailsId = $props.id();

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
  const captions = $derived(unavailable || snapshot?.captionScanning?.workerStatus === CaptionWorkerStatus.NOT_CONFIGURED
    ? undefined : snapshot?.captionScanning);
  const captionWorker = $derived.by(() => {
    switch (captions?.workerStatus) {
      case CaptionWorkerStatus.CHECKING: return 'Connecting…';
      case CaptionWorkerStatus.READY: return captions.active ? 'Scanning' : 'Ready';
      case CaptionWorkerStatus.UNAVAILABLE: return 'Unavailable · retrying';
      case CaptionWorkerStatus.MODELS_UNAVAILABLE: return 'Disabled or model unavailable';
      default: return 'Unknown';
    }
  });
  const captionTotal = $derived(captions ? captions.processedFiles + captions.pendingFiles + captions.failedFiles : 0n);
  const captionActive = $derived(!!captions && (captions.active || captions.pendingFiles > 0n
    || captions.workerStatus === CaptionWorkerStatus.CHECKING || captions.workerStatus === CaptionWorkerStatus.UNAVAILABLE
    || (captions.workerStatus === CaptionWorkerStatus.READY && !captions.countsReady)));
  const captionWarning = $derived(!!captions && (captions.failedFiles > 0n || captions.workerStatus === CaptionWorkerStatus.UNAVAILABLE));
  const pollingActive = $derived(display.active || faceActive || captionActive);
  const nativeText = $derived((faces || captions) && display.text === 'Index up to date' ? 'Content index up to date' : display.text);
  const faceWarning = $derived(!!faces && (faces.failedFiles > 0n || faces.workerStatus === FaceWorkerStatus.UNAVAILABLE
    || faces.workerStatus === FaceWorkerStatus.MODELS_UNAVAILABLE));

  function showDetails() {
    clearTimeout(hoverTimer);
    if (!details.matches(':popover-open')) details.showPopover();
    positionDetails();
  }

  function positionDetails() {
    if (!details?.matches(':popover-open')) return;
    const anchor = trigger.getBoundingClientRect();
    details.style.left = `${Math.max(8, Math.min(anchor.left, document.documentElement.clientWidth - details.offsetWidth - 8))}px`;
    details.style.bottom = `${Math.max(8, window.innerHeight - anchor.top + 6)}px`;
  }

  function hideOnLeave(event: PointerEvent) {
    if (event.pointerType !== 'mouse' || pinned) return;
    clearTimeout(hoverTimer);
    hoverTimer = setTimeout(() => details.hidePopover(), 160);
  }

  function toggleDetails() {
    if (pinned) {
      pinned = false;
      details.hidePopover();
    } else {
      pinned = true;
      showDetails();
    }
  }

  $effect(() => () => clearTimeout(hoverTimer));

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

<svelte:window onresize={positionDetails} />

<button type="button" class="indexing-status" aria-label="Indexing status" aria-describedby={`${detailsId}-summary`}
  aria-controls={detailsId} aria-expanded={expanded} bind:this={trigger} onclick={toggleDetails}
  onpointerenter={(event) => { if (event.pointerType === 'mouse') showDetails(); }} onpointerleave={hideOnLeave}>
  <span class="status-icon" class:working={display.active} class:warning={unavailable}>
    <Icon name={unavailable ? 'info' : display.active ? 'refresh' : 'check'} size={16} />
  </span>
  {#if faces}
    <span class="status-icon face-icon" class:working={faces.active} class:warning={faceWarning}
      class:muted={faces.workerStatus === FaceWorkerStatus.NOT_CONFIGURED}>
      <Icon name={faces.active ? 'face-scan' : 'person'} size={17} />
    </span>
  {/if}
  {#if captions}
    <span class="status-icon" class:working={captions.active} class:warning={captionWarning}
      class:muted={captions.workerStatus === CaptionWorkerStatus.MODELS_UNAVAILABLE}>
      <Icon name="sparkles" size={16} />
    </span>
  {/if}
</button>
<span class="drive-sr-only" id={`${detailsId}-summary`}>{nativeText}{faces ? `. Face worker: ${faceWorker}` : ''}{captions ? `. Florence-2: ${captionWorker}` : ''}</span>
<section class="indexing-details" id={detailsId} aria-label="Indexing details" popover="auto" bind:this={details}
  onpointerenter={() => clearTimeout(hoverTimer)} onpointerleave={hideOnLeave}
  ontoggle={(event) => { expanded = event.newState === 'open'; if (!expanded) pinned = false; }}>
  <span>{nativeText}</span>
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
      <span>{faceTotal.toLocaleString()} eligible {faceTotal === 1n ? 'file' : 'files'} · {vaultUnlocked ? 'Vault included' : 'Open only'}</span>
      <div class="scan-counts" aria-label="Face scanning counts">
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
  {#if captions}
    <span>Florence-2: {captionWorker}</span>
    {#if captions.countsReady}
      <div class="scan-counts" aria-label="Florence-2 scanning counts">
        <span>{captions.processedFiles.toLocaleString()} processed</span>
        <span>{captions.pendingFiles.toLocaleString()} pending</span>
        <span>{captions.skippedFiles.toLocaleString()} skipped</span>
        <span class:failed={captions.failedFiles > 0n}>{captions.failedFiles.toLocaleString()} failed</span>
      </div>
      {#if captionTotal > 0n && captions.pendingFiles > 0n}
        <progress aria-label="Florence-2 scanning progress" max="100"
          value={Number((captions.processedFiles + captions.failedFiles) * 10000n / captionTotal) / 100}></progress>
      {/if}
    {:else if captions.workerStatus === CaptionWorkerStatus.READY || captions.workerStatus === CaptionWorkerStatus.CHECKING}
      <span>Checking photo counts…</span>
    {/if}
  {/if}
</section>

<style>
  .indexing-status { display: inline-flex; flex: none; align-items: center; gap: .35rem; padding: .2rem .32rem; border: 0; border-radius: .35rem; background: transparent; color: var(--drive-text); cursor: pointer; }
  .indexing-status:hover, .indexing-status[aria-expanded="true"] { background: var(--drive-hover); }
  .status-icon { display: grid; place-items: center; }
  .status-icon.working { color: var(--drive-accent); }
  .status-icon.warning { color: var(--drive-error); }
  .status-icon.muted { color: var(--drive-muted); }
  .indexing-details { position: fixed; inset: auto; margin: 0; padding: .65rem .8rem; box-sizing: border-box;
    width: max-content; max-width: min(23rem, calc(100vw - 1rem)); border: 1px solid var(--drive-border);
    border-radius: .55rem; background: var(--drive-panel); color: var(--drive-text);
    font-size: .78rem; box-shadow: 0 .45rem 1.4rem var(--drive-shadow); }
  .indexing-details:popover-open { display: grid; gap: .32rem; }
  .face-worker { overflow-wrap: anywhere; }
  .face-exclusions { line-height: 1.35; }
  .scan-counts { display: flex; flex-wrap: wrap; column-gap: 0.6rem; row-gap: 0.15rem; font-variant-numeric: tabular-nums; }
  .scan-counts span { white-space: nowrap; }
  .failed { color: var(--drive-error); }
  progress { display: block; width: 100%; height: 0.3rem; accent-color: var(--drive-accent); }
</style>
