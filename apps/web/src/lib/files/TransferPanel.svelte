<script lang="ts">
  import Icon from './Icon.svelte';
  import { TransferDirection, type ActiveTransfer } from '../gen/arcdos/files/v1/files_pb';
  import { isActiveTransfer, type TransferCounts, type TransferJob, type TransferStatus } from './transfers';

  interface Props {
    jobs: readonly TransferJob[];
    remoteTransfers: readonly ActiveTransfer[];
    counts: TransferCounts;
    onCancel: (id: number) => void;
    onRetry: (id: number) => void;
    onDismiss: (id: number) => void;
  }

  let { jobs, remoteTransfers, counts, onCancel, onRetry, onDismiss }: Props = $props();
  let expanded = $state(false);
  let trigger = $state<HTMLButtonElement>();
  let active = $derived(jobs.filter(isActiveTransfer));
  let interrupted = $derived(jobs.filter((job) => job.status === 'failed'));
  let history = $derived(jobs.filter((job) => job.status === 'completed' || job.status === 'canceled').reverse());
  let failed = $derived(interrupted.length);
  let summary = $derived(`${counts.completed} of ${counts.total} complete${remoteTransfers.length ? `, ${remoteTransfers.length} active on other devices or tabs` : ''}`);
  let total = $derived(active.reduce((sum, job) => sum + job.total, 0)
    + remoteTransfers.reduce((sum, job) => sum + Number(job.sizeBytes), 0));
  let transferred = $derived(active.reduce((sum, job) =>
    sum + (job.status === 'queued' || job.status === 'hashing' ? 0 : Math.min(job.bytes, job.total)), 0)
    + remoteTransfers.reduce((sum, job) => sum + Number(job.transferredBytes), 0));
  let overall = $derived(total ? Math.floor(transferred / total * 100)
    : !active.length && counts.total ? Math.floor(counts.completed / counts.total * 100) : 0);

  function minimize(event: KeyboardEvent) {
    if (!expanded || event.key !== 'Escape') return;
    event.preventDefault();
    expanded = false;
    trigger?.focus();
  }

  const labels: Record<TransferStatus, string> = {
    queued: 'Queued',
    choosing: 'Choose where to save',
    hashing: 'Checking file',
    uploading: 'Uploading',
    committing: 'Publishing',
    downloading: 'Downloading',
    canceling: 'Canceling',
    completed: 'Complete',
    failed: 'Interrupted',
    canceled: 'Canceled'
  };

  function percentage(job: TransferJob) {
    if (job.status === 'completed') return 100;
    return job.total ? Math.min(100, Math.floor(job.bytes / job.total * 100)) : 0;
  }

  function remotePercentage(job: ActiveTransfer) {
    return job.sizeBytes ? Math.min(100, Number(job.transferredBytes * 100n / job.sizeBytes)) : 0;
  }

  function isProgress(job: TransferJob) {
    return ['hashing', 'uploading', 'committing', 'downloading'].includes(job.status);
  }
</script>

{#if jobs.length || remoteTransfers.length}
  <!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape minimizes the panel from any focused transfer control.) -->
  <section class="transfers" aria-label="Transfers" onkeydown={minimize}>
    <button
      type="button"
      class="transfer-toggle"
      bind:this={trigger}
      aria-label={`Transfers, ${summary}${failed ? `, ${failed} interrupted` : ''}${total ? `, ${overall}% of active bytes transferred` : ''}`}
      title={expanded ? 'Minimize transfers' : 'Expand transfers'}
      aria-expanded={expanded}
      aria-controls="transfer-jobs"
      onclick={() => { expanded = !expanded; }}
    >
      <Icon name="download" size={15} />
      <span class="indicator">
        <span class="track" class:interrupted={!!failed} aria-hidden="true">
          <span style:width={`${overall}%`}></span>
        </span>
        <span class="count">{counts.completed}/{counts.total + remoteTransfers.length}</span>
      </span>
      <span class:rotated={expanded}><Icon name="chevron-down" size={12} /></span>
    </button>
    <div class="transfer-details" id="transfer-jobs" hidden={!expanded}>
      <div class="panel-heading">
        <strong>Transfers</strong>
        <span>{counts.completed}/{counts.total}{failed ? ` · ${failed} interrupted` : ''}</span>
      </div>
      {#if remoteTransfers.length}
        <div class="panel-heading remote-heading">Other devices and tabs</div>
        <ul aria-label="Transfers on other devices and tabs">
          {#each remoteTransfers as job (job.transferId)}
            {@const upload = job.direction === TransferDirection.UPLOAD}
            {@const phase = upload ? 'Uploading' : 'Downloading'}
            <li>
              <div class="job-title">
                <Icon name={upload ? 'upload' : 'download'} size={16} />
                <strong title={job.name}>{job.name}</strong>
                <span class="phase">{phase}</span>
              </div>
              <div class="job-progress">
                <progress aria-label={`${phase} ${job.name}`} max="100" value={remotePercentage(job)}></progress>
                <span aria-hidden="true">{remotePercentage(job)}%</span>
              </div>
            </li>
          {/each}
        </ul>
      {/if}
      <ul>
        {#each [...active, ...interrupted, ...history] as job (job.id)}
          <li>
            <div class="job-title">
              <Icon name={job.direction} size={16} />
              <strong title={job.name}>{job.name}</strong>
              <span class="phase" class:failed={job.status === 'failed'} aria-live="polite">
                {labels[job.status]}
              </span>
            </div>
            {#if isProgress(job)}
              <div class="job-progress">
                <progress aria-label={`${labels[job.status]} ${job.name}`} max="100" value={percentage(job)}></progress>
                <span aria-hidden="true">{percentage(job)}%</span>
              </div>
            {/if}
            {#if job.message}
              <p>{job.message}</p>
            {/if}
            {#if job.canRetry || job.canCancel || job.canDismiss}
              <div class="job-actions">
                {#if job.canRetry}
                  <button type="button" aria-label={`Retry ${job.name}`} onclick={() => onRetry(job.id)}>Retry</button>
                {/if}
                {#if job.canCancel}
                  <button type="button" aria-label={`Cancel ${job.name}`} onclick={() => onCancel(job.id)}>Cancel</button>
                {/if}
                {#if job.canDismiss}
                  <button type="button" aria-label={`Dismiss ${job.name}`} onclick={() => onDismiss(job.id)}>Dismiss</button>
                {/if}
              </div>
            {/if}
          </li>
        {/each}
      </ul>
    </div>
  </section>
{/if}

<style>
  .transfers {
    position: relative;
    flex: none;
  }

  button {
    font: inherit;
    cursor: pointer;
  }

  button:focus-visible {
    outline: 2px solid var(--drive-accent, #246146);
    outline-offset: -2px;
  }

  .transfer-toggle {
    display: flex;
    align-items: center;
    gap: .35rem;
    min-height: 2rem;
    padding: .18rem .45rem;
    border: 1px solid var(--drive-border);
    border-radius: .48rem;
    color: inherit;
    text-align: start;
    background: var(--drive-panel);
  }

  .transfer-toggle:hover { background: var(--drive-hover); }
  .transfer-toggle > span:last-child { display: flex; }

  .indicator {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: .35rem;
    width: 5.3rem;
  }

  .count {
    color: var(--drive-muted);
    font-size: .75rem;
    font-variant-numeric: tabular-nums;
    line-height: 1.1;
    white-space: nowrap;
  }

  .track {
    height: .25rem;
    overflow: hidden;
    border-radius: 1rem;
    background: var(--drive-border);
  }

  .track > span {
    display: block;
    height: 100%;
    background: var(--drive-accent);
  }

  .track.interrupted {
    background: var(--drive-error);
  }

  .transfer-details {
    position: absolute;
    z-index: 7;
    inset: calc(100% + .45rem) 0 auto auto;
    width: min(24rem, calc(100vw - 1.5rem));
    overflow: hidden;
    border: 1px solid var(--drive-border);
    border-radius: .65rem;
    background: var(--drive-panel);
    box-shadow: 0 .6rem 2rem var(--drive-shadow);
  }

  .panel-heading {
    display: flex;
    align-items: center;
    gap: .55rem;
    padding: .6rem .8rem;
    border-bottom: 1px solid var(--drive-border);
    color: var(--drive-muted);
    font-size: .75rem;
  }

  .panel-heading strong { color: var(--drive-text); }
  .remote-heading { background: var(--drive-surface); }
  .rotated {
    transform: rotate(180deg);
  }

  ul {
    max-height: min(20rem, 42vh);
    margin: 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }

  li {
    padding: .65rem .8rem;
  }

  li + li {
    border-top: 1px solid var(--drive-border, #dbe1db);
  }

  .job-title,
  .job-progress,
  .job-actions {
    display: flex;
    align-items: center;
    gap: .45rem;
  }

  strong {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    font-size: .85rem;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .phase,
  .job-progress,
  p {
    color: var(--drive-muted, #516458);
    font-size: .75rem;
  }

  .phase.failed {
    color: var(--drive-error, #8d3828);
  }

  .job-progress,
  .job-actions,
  p {
    margin: .35rem 0 0;
  }

  progress {
    flex: 1;
    min-width: 0;
    height: .45rem;
    accent-color: var(--drive-accent, #246146);
  }

  .job-actions {
    justify-content: flex-end;
  }

  .job-actions button {
    min-height: 1.8rem;
    padding: .1rem .45rem;
    border: 1px solid var(--drive-border, #dbe1db);
    border-radius: .35rem;
    color: var(--drive-text, #24332a);
    background: var(--drive-surface, #fff);
    font-size: .75rem;
  }

  @media (max-width: 630px) {
    .transfers { position: static; }
    .transfer-details { inset: calc(100% + .3rem) .75rem auto auto; }
    .indicator { width: 3.65rem; }
  }
</style>
