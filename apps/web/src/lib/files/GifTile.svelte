<script lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';
  import { loadPreview, type ContentLoader } from './preview';
  import type { GifPlayback } from './thumbnail-frame';

  let { entry, still, mode, load, contain }: {
    entry: Entry;
    still: string;
    mode: GifPlayback;
    load: ContentLoader;
    contain: boolean;
  } = $props();

  let image = $state<HTMLImageElement>();
  let visible = $state(false);
  let hover = $state(false);
  let animated = $state<string>();

  $effect(() => {
    if (!image || mode !== 'always') return;
    const observer = new IntersectionObserver(([entry]) => { visible = entry.isIntersecting; });
    observer.observe(image);
    return () => {
      observer.disconnect();
      visible = false;
    };
  });

  $effect(() => {
    if (!(mode === 'always' && visible) && !(mode === 'hover' && hover)) return;
    const file = entry;
    const request = new AbortController();
    void loadPreview(file, load, AbortSignal.any([request.signal, AbortSignal.timeout(10_000)])).then((result) => {
      if (!request.signal.aborted && result.kind === 'image') animated = URL.createObjectURL(result.blob);
    }).catch(() => undefined);
    return () => {
      request.abort();
      if (animated) URL.revokeObjectURL(animated);
      animated = undefined;
    };
  });
</script>

<img bind:this={image} class:contain src={animated ?? still} alt="" draggable="false" decoding="async"
  onpointerenter={(event) => { if (event.pointerType !== 'touch') hover = true; }}
  onpointerleave={() => { hover = false; }} />

<style>
  img { width: 100%; height: 100%; object-fit: cover; }
  .contain { object-fit: contain; }
</style>
