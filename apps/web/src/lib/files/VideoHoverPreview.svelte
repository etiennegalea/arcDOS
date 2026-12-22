<script lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';
  import type { ContentLoader } from './preview';
  import { boundedVideoSource } from './thumbnail-frame';

  let { entry, type, load, contain }: { entry: Entry; type: string; load: ContentLoader; contain: boolean } = $props();
  let element = $state<HTMLVideoElement>();
  let playing = $state(false);

  $effect(() => {
    if (!element) return;
    const video: HTMLVideoElement = element;
    const file = entry;
    const mediaType = type;
    const content = load;
    const lifetime = new AbortController();
    const { signal } = lifetime;
    let timer = setTimeout(() => { void start(); }, 200);

    function stop() {
      if (signal.aborted) return;
      clearTimeout(timer);
      lifetime.abort();
      playing = false;
      if (video.hasAttribute('src')) {
        video.pause();
        video.removeAttribute('src');
        video.load();
      }
    }

    async function start() {
      if (document.hidden) { stop(); return; }
      timer = setTimeout(stop, 8_000);
      try {
        const source = await boundedVideoSource(file, mediaType, content, video, signal);
        if (!source) { stop(); return; }
        signal.throwIfAborted();
        video.muted = true;
        video.src = source;
        await video.play();
        signal.throwIfAborted();
        playing = true;
        clearTimeout(timer);
        timer = setTimeout(stop, 4_000);
      } catch {
        stop();
      }
    }

    video.addEventListener('ended', stop, { signal });
    video.addEventListener('error', stop, { signal });
    document.addEventListener('visibilitychange', () => { if (document.hidden) stop(); }, { signal });
    return stop;
  });
</script>

<video class="video-hover-preview" class:playing class:contain bind:this={element}
  aria-hidden="true" muted playsinline preload="none"></video>

<style>
  .video-hover-preview {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    visibility: hidden;
    object-fit: cover;
    pointer-events: none;
  }
  .playing { visibility: visible; }
  .contain { object-fit: contain; }
</style>
