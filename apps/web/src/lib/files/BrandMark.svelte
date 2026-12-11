<script lang="ts">
  import { onMount } from 'svelte';
  import Icon from './Icon.svelte';

  let { busy = false }: { busy?: boolean } = $props();
  let lights: HTMLSpanElement;
  let hovering = $state(false);
  let reducedMotion = $state(false);

  onMount(() => {
    const preference = window.matchMedia('(prefers-reduced-motion: reduce)');
    const sync = () => { reducedMotion = preference.matches; };
    sync();
    preference.addEventListener('change', sync);
    return () => preference.removeEventListener('change', sync);
  });

  $effect(() => {
    const speed = busy ? 3.6 : hovering ? 1.8 : 1;
    if (reducedMotion) return;
    // Keep each blob's position when changing speed.
    for (const animation of lights.getAnimations({ subtree: true })) animation.updatePlaybackRate(speed);
  });
</script>

<span class="brand-mark" aria-hidden="true"
  onpointerenter={(event) => { hovering = event.pointerType !== 'touch'; }}
  onpointerleave={() => { hovering = false; }}>
  <span class="lights" bind:this={lights}><i></i><i></i><i></i><i></i></span>
  <span class="glyph"><Icon name="folder" size={22} /></span>
</span>

<style>
  .brand-mark {
    position: relative;
    isolation: isolate;
    display: grid;
    place-items: center;
    flex: none;
    width: 2.45rem;
    aspect-ratio: 1;
    overflow: hidden;
    border-radius: 0.72rem;
    background: #101d2a;
    color: #f5fffc;
    box-shadow: inset 0 0 0 1px #b1f4ec38;
  }
  .lights { position: absolute; z-index: -1; inset: 0; }
  .lights i {
    position: absolute;
    width: 88%;
    aspect-ratio: 1;
    background: radial-gradient(circle, var(--light), transparent 68%);
  }
  .lights i:nth-child(1) { --light: #42ebbb; left: -20%; top: -19%; animation: drift 8s -2s ease-in-out infinite; }
  .lights i:nth-child(2) { --light: #5485f9; left: 36%; top: 0; animation: drift 11s -4s ease-in-out infinite reverse; }
  .lights i:nth-child(3) { --light: #a571fd; left: 0; top: 41%; animation: drift 9s -5s ease-in-out infinite; }
  .lights i:nth-child(4) { --light: #fca98b; left: 46%; top: 51%; animation: drift 13s -7s ease-in-out infinite reverse; }
  .glyph { display: grid; filter: drop-shadow(0 1px 2px #0e172c); }

  @keyframes drift {
    0%, 100% { transform: translate(-12%, 4%) scale(0.86); }
    28% { transform: translate(35%, -22%) scale(1.09, 0.88); }
    57% { transform: translate(10%, 28%) scale(0.84, 1.15); }
    79% { transform: translate(-28%, 14%) scale(1.15, 0.94); }
  }

  @media (prefers-reduced-motion: reduce) {
    .lights i:nth-child(n) { animation: none; }
  }
</style>
