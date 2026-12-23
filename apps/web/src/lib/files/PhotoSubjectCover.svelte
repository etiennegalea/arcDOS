<script lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';
  import { rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';
  import { cachedThumbnail } from './thumbnail-frame';

  let { client, entry, faceId }: { client: FileClient; entry: Entry; faceId?: string } = $props();
  let cover: HTMLElement;
  let url = $state('');

  $effect(() => {
    const source = client;
    const file = entry;
    const face = faceId;
    const request = new AbortController();
    url = '';
    const observer = new IntersectionObserver(([record]) => {
      if (!record?.isIntersecting) return;
      observer.disconnect();
      void load();
    });
    observer.observe(cover);

    async function load() {
      try {
        const signal = request.signal;
        let blob: Blob | undefined;
        if (face) {
          const result = await source.search.getPhotoFaces({
            entryId: file.entryId, expectedRevision: file.revision, omitGroups: true
          }, rpcOptions(signal));
          const bytes = result.faces.find((item) => item.faceId === face && !item.hidden)?.thumbnail;
          if (bytes?.length) blob = new Blob([new Uint8Array(bytes).buffer], { type: 'image/jpeg' });
        } else {
          blob = (await cachedThumbnail(file, source, signal))?.blob;
        }
        if (blob && !signal.aborted) url = URL.createObjectURL(blob);
      } catch {
        // Keep the placeholder if the file changed or its cover is unavailable.
      }
    }

    return () => {
      request.abort();
      observer.disconnect();
      if (url) URL.revokeObjectURL(url);
    };
  });
</script>

<span class="cover" class:face-cover={Boolean(faceId)} bind:this={cover}>
  {#if url}<img src={url} alt="" draggable="false" />
  {:else}<Icon name={faceId ? 'person' : 'paw'} size={28} />{/if}
</span>

<style>
  .cover { display: grid; place-items: center; aspect-ratio: 1; width: 100%; overflow: hidden; background: var(--drive-bg); color: var(--drive-muted); }
  img { width: 100%; height: 100%; object-fit: cover; }
  .face-cover img { object-fit: contain; }
</style>
