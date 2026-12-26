<script lang="ts">
  import type { Entry } from '../gen/arcdos/files/v1/files_pb';
  import { rpcOptions, type FileClient } from './client';
  import Icon from './Icon.svelte';
  import { cachedThumbnail } from './thumbnail-frame';

  let { client, entry, faceId, pet = false }: { client: FileClient; entry: Entry; faceId?: string; pet?: boolean } = $props();
  let url = $state('');

  $effect(() => {
    const source = client;
    const file = entry;
    const face = faceId;
    const petsOnly = pet;
    const request = new AbortController();
    url = '';
    void load();

    async function load() {
      try {
        const signal = request.signal;
        let blob: Blob | undefined;
        if (face) {
          const result = await source.search.getPhotoFaces({
            entryId: file.entryId, expectedRevision: file.revision, omitGroups: true, petsOnly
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
      if (url) URL.revokeObjectURL(url);
    };
  });
</script>

<span class="face-tile-picture">
  {#if url}<img src={url} alt="" draggable="false" />
  {:else}<Icon name={pet ? 'paw' : 'person'} size={28} />{/if}
</span>
