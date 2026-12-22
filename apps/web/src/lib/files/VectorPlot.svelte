<script module lang="ts">
  export type PlotStatus = 'loading' | 'ready' | 'unavailable';
</script>

<script lang="ts">
  import { onMount, untrack } from 'svelte';
  import type { FileClient } from './client';
  import type { ColorMode, Connection, Point } from './vector-map';
  import type { createVectorRenderer } from './vector-renderer';

  let { label, points, thumbnailClient, colorMode = 'extension', connections, activePoint, activeNeighbors = [], autoRotate = true,
    shown = true, showThumbnails = true, lightCanvas = false, status = $bindable<PlotStatus>('loading'), onHover, onSelect }: {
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
    lightCanvas?: boolean;
    status?: PlotStatus;
    onHover: (id: string) => void;
    onSelect: (id: string) => void;
  } = $props();
  let canvas: HTMLCanvasElement;
  let renderer = $state.raw<ReturnType<typeof createVectorRenderer>>();
  const ready = $derived(status === 'ready' && shown && points.length > 0);

  onMount(() => {
    let mounted = true;
    function unavailable() {
      renderer?.dispose();
      renderer = undefined;
      status = 'unavailable';
    }
    void import('./vector-renderer').then(({ createVectorRenderer }) => {
      if (!mounted) return;
      renderer = createVectorRenderer(canvas, (id) => onHover(id), (id) => onSelect(id), unavailable);
      status = 'ready';
    }).catch(() => { if (mounted) unavailable(); });
    return () => {
      mounted = false;
      renderer?.dispose();
    };
  });

  $effect(() => { renderer?.setPoints(points, untrack(() => colorMode)); });
  $effect(() => { renderer?.setThumbnailLoader(shown ? thumbnailClient : undefined); });
  $effect(() => { renderer?.setThumbnailsEnabled(showThumbnails); });
  $effect(() => { renderer?.setColors(colorMode); });
  $effect(() => { renderer?.setLightCanvas(lightCanvas); });
  $effect(() => { renderer?.setAutoRotate(autoRotate); });
  $effect(() => { renderer?.setConnections(connections); });
  $effect(() => { renderer?.highlight(activePoint, activeNeighbors); });

  export function reset() { renderer?.reset(); }
  export function focus(point: Point) { renderer?.focus(point); }
</script>

<canvas bind:this={canvas} aria-label={`${label}. Use arrow keys to orbit and plus or minus to zoom.`}
  tabindex={ready ? 0 : undefined} aria-hidden={!ready} class:ready></canvas>

<style>
  canvas { display: block; width: 100%; height: 100%; opacity: 0; touch-action: none; transition: opacity 240ms ease-out; }
  canvas.ready { opacity: 1; cursor: grab; }
  canvas.ready:active { cursor: grabbing; }
  canvas:focus-visible { outline: 2px solid var(--plot-focus, #b5cfff); outline-offset: -3px; }
  @media (prefers-reduced-motion: reduce) { canvas { transition: none; } }
</style>
