<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';

  let { message, warning = false, action }: {
    message: string;
    warning?: boolean;
    action?: { label: string; run: () => void };
  } = $props();
  let shown = $state(true);
  let timeout: ReturnType<typeof setTimeout>;

  function dismiss() {
    clearTimeout(timeout);
    shown = false;
  }

  function startTimer() {
    clearTimeout(timeout);
    timeout = setTimeout(dismiss, action ? 8_000 : 5_000);
  }

  onMount(() => {
    startTimer();
    return () => clearTimeout(timeout);
  });
</script>

{#if shown}
  <div class="toast" class:warning onfocusin={() => clearTimeout(timeout)}
    onfocusout={(event) => { if (!event.currentTarget.contains(event.relatedTarget as Node | null)) startTimer(); }}>
    <span class="icon"><Icon name={warning || action ? 'info' : 'check'} size={18} /></span>
    <p role={warning ? 'alert' : 'status'}>{message}</p>
    {#if action}
      <button type="button" class="action" onclick={() => { dismiss(); action?.run(); }}>{action.label}</button>
    {/if}
    <button type="button" class="dismiss" aria-label="Dismiss notification" onclick={dismiss}><Icon name="close" size={16} /></button>
  </div>
{/if}

<style>
  .toast {
    display: flex;
    align-items: flex-start;
    gap: 0.6rem;
    padding: 0.6rem;
    border: 1px solid var(--drive-success-border);
    border-radius: 0.65rem;
    background: var(--drive-success-bg);
    color: var(--drive-success-text);
    box-shadow: 0 0.45rem 1.5rem var(--drive-shadow);
    pointer-events: auto;
    animation: toast-enter 180ms ease-out;
  }
  .toast.warning { background: var(--drive-warning-bg); border-color: var(--drive-warning-border); color: var(--drive-warning-text); }
  .icon { display: grid; flex: none; place-items: center; min-height: 1.8rem; }
  p { flex: 1; min-width: 0; align-self: center; margin: 0; overflow-wrap: anywhere; }
  button { flex: none; min-height: 1.8rem; border: 1px solid transparent; border-radius: 0.35rem; background: transparent; color: inherit; }
  button:hover { background: var(--drive-hover); }
  .action { padding: 0.1rem 0.4rem; border-color: var(--drive-border); background: var(--drive-surface); color: var(--drive-text); }
  .dismiss { display: grid; width: 1.8rem; padding: 0; place-items: center; }
  @keyframes toast-enter { from { opacity: 0; transform: translateY(0.35rem); } }
  @media (prefers-reduced-motion: reduce) { .toast { animation: none; } }
</style>
