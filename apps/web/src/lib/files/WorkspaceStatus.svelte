<script lang="ts">
  import { resolve } from '$app/paths';
  import { onMount } from 'svelte';
  import { checkHealth } from '../health';

  let health = $state<'Checking' | 'Active' | 'Inactive'>('Checking');

  onMount(() => {
    const controller = new AbortController();
    let checking = false;

    async function refresh() {
      if (document.hidden || checking) return;
      checking = true;
      try {
        const ready = await checkHealth(window.location.origin, controller.signal);
        if (!controller.signal.aborted) health = ready ? 'Active' : 'Inactive';
      } catch {
        if (!controller.signal.aborted) health = 'Inactive';
      } finally {
        checking = false;
      }
    }

    void refresh();
    const interval = setInterval(refresh, 30_000);
    document.addEventListener('visibilitychange', refresh);
    return () => {
      controller.abort();
      clearInterval(interval);
      document.removeEventListener('visibilitychange', refresh);
    };
  });
</script>

<a class="drive-status" class:active={health === 'Active'} class:inactive={health === 'Inactive'}
  href={resolve('status/')} title="Open the server status page" data-sveltekit-reload>
  <span class="dot" aria-hidden="true"></span>
  <span aria-live="polite">{health}</span>
</a>

<style>
  a {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    color: var(--drive-muted);
    font-weight: 650;
    text-underline-offset: 0.18em;
  }
  a.active { color: var(--drive-success-text); }
  a.inactive { color: var(--drive-error); }
  .dot {
    width: 0.45rem;
    height: 0.45rem;
    border-radius: 50%;
    background: currentColor;
  }
</style>
