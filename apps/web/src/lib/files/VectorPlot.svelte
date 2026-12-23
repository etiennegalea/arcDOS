<script module lang="ts">
  export type PlotStatus = 'loading' | 'ready' | 'unavailable';
</script>

<script lang="ts">
  import VectorLegend from './VectorLegend.svelte';
  import { onMount, untrack, type Snippet } from 'svelte';
  import type { FileClient } from './client';
  import { colorGroup, groupColor, type ColorMode, type Connection, type Point } from './vector-map';
  import type { createVectorRenderer } from './vector-renderer';

  let { label, points, thumbnailClient, colorMode = 'extension', connections, activePoint, activeNeighbors = [], autoRotate = true,
    shown = true, showThumbnails = true, busy = false, children, toggleableLegend = false, status = $bindable<PlotStatus>('loading'), onHover, onSelect, hovering = true }: {
    label: string;
    points: Point[];
    thumbnailClient: FileClient;
    colorMode?: ColorMode;
    connections?: Connection[];
    activePoint?: Point;
    activeNeighbors?: Point[];
    autoRotate?: boolean;
    shown?: boolean;
    showThumbnails?: boolean;
    busy?: boolean;
    children?: Snippet;
    toggleableLegend?: boolean;
    status?: PlotStatus;
    hovering?: boolean;
    onHover: (id: string) => void;
    onSelect: (id: string) => void;
  } = $props();
  let lightCanvas = $state(false);
  let legendGroup = $state<string>();
  let marker: HTMLDivElement;

  function project(x: number, y: number, thumbnail: boolean) {
    marker.hidden = x < 0;
    marker.style.left = x + '%';
    marker.style.top = y + '%';
    marker.classList.toggle('thumbnail', thumbnail);
    marker.style.setProperty('--shift', x < 25 ? '0%' : x > 75 ? '-100%' : '-50%');
    marker.style.setProperty('--offset', y < 15 ? 'auto' : 'calc(100% + 11px)');
    marker.style.setProperty('--below', y < 15 ? 'calc(100% + 11px)' : 'auto');
  }

  let canvas: HTMLCanvasElement;
  let renderer = $state.raw<ReturnType<typeof createVectorRenderer>>();
  const ready = $derived(status === 'ready' && shown && points.length > 0);

  onMount(() => {
    const root = document.documentElement;
    const systemDark = window.matchMedia('(prefers-color-scheme: dark)');
    function syncTheme() {
      const theme = root.dataset.theme;
      lightCanvas = theme === 'light' || (theme !== 'dark' && !systemDark.matches);
    }
    syncTheme();
    const observer = new MutationObserver(syncTheme);
    observer.observe(root, { attributes: true, attributeFilter: ['data-theme'] });
    systemDark.addEventListener('change', syncTheme);
    let mounted = true;
    function unavailable() {
      renderer?.dispose();
      renderer = undefined;
      status = 'unavailable';
    }
    void import('./vector-renderer').then(({ createVectorRenderer }) => {
      if (!mounted) return;
      renderer = createVectorRenderer(canvas, (id) => onHover(id), (id) => onSelect(id), unavailable, project);
      status = 'ready';
    }).catch(() => { if (mounted) unavailable(); });
    return () => {
      observer.disconnect();
      systemDark.removeEventListener('change', syncTheme);
      mounted = false;
      renderer?.dispose();
    };
  });

  $effect(() => { renderer?.setShown(shown); });
  $effect(() => { renderer?.setPoints(points, untrack(() => colorMode)); });
  $effect(() => { renderer?.setThumbnailLoader(shown ? thumbnailClient : undefined); });
  $effect(() => { renderer?.setThumbnailsEnabled(showThumbnails); });
  $effect(() => {
    renderer?.setLightCanvas(lightCanvas);
    renderer?.setColors(colorMode);
  });
  $effect(() => { renderer?.setAutoRotate(shown && autoRotate); });
  $effect(() => { renderer?.setConnections(connections); });
  $effect(() => { renderer?.highlight(legendGroup === undefined ? activePoint : undefined, activeNeighbors, hovering, legendGroup); });

  export function reset() { renderer?.reset(); }
  export function focus(point: Point) { renderer?.focus(point); }
</script>

<div class="map-viewport" class:light-canvas={lightCanvas} aria-busy={busy}>
  <canvas bind:this={canvas} aria-label={`${label}. Use arrow keys to orbit and plus or minus to zoom.`}
    tabindex={ready ? 0 : undefined} aria-hidden={!ready} class:ready></canvas>
  <div bind:this={marker} class="marker" hidden={!activePoint || !ready || legendGroup !== undefined}
    style:--point={activePoint && groupColor(colorGroup(activePoint.file, colorMode), colorMode, lightCanvas)}>
    <span>{activePoint?.file.entry?.name}</span>
  </div>
  {#if ready}
    <VectorLegend {points} {lightCanvas} mode={colorMode} toggleable={toggleableLegend} onHover={(group) => { legendGroup = group; }} />
  {/if}
  {@render children?.()}
</div>

<style>
  .map-viewport { flex: 1; min-width: 0; position: relative; min-height: 0; overflow: hidden; background: radial-gradient(ellipse at 48% 42%, #1c2b43 0%, #111b2c 46%, #0a111d 88%); color: #e2e8f0; }
  .light-canvas {
    --plot-overlay: #f9fbfff5;
    --plot-border: #8da1bfaa;
    --plot-text: #1b2a41;
    --legend-shadow: 0 1px 3px white;
    --plot-muted: #495e7d;
    --plot-hover: #dfe9f8;
    --plot-focus: #315a93;
    background: radial-gradient(ellipse at 48% 42%, #fafcff 0%, #eaf0f9 52%, #d8e2f1 100%);
    color: var(--plot-text);
  }
  canvas { display: block; width: 100%; height: 100%; opacity: 0; touch-action: none; transition: opacity 240ms ease-out; }
  canvas.ready { opacity: 1; cursor: grab; }
  canvas.ready:active { cursor: grabbing; }
  canvas:focus-visible { outline: 2px solid var(--plot-focus, #b5cfff); outline-offset: -3px; }
  @media (prefers-reduced-motion: reduce) { canvas { transition: none; } }
  .marker { position: absolute; transform: translate(-50%, -50%); pointer-events: none; z-index: 1; }
  .marker:not(:global(.thumbnail)) { width: 18px; height: 18px; border-radius: 50%; background: var(--point); outline: 2px solid var(--plot-text, white); outline-offset: 5px; }
  .marker:global(.thumbnail) { width: 34px; height: 34px; }
  .marker span { position: absolute; bottom: var(--offset); top: var(--below); left: 50%; transform: translateX(var(--shift)); padding: 0.4rem 0.65rem; max-width: 13rem; overflow: hidden; white-space: nowrap; text-overflow: ellipsis; border-radius: 6px; background: white; color: #17212b; font-size: 0.8125rem; }
</style>
