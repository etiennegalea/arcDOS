<script lang="ts">
  let { busy = false }: { busy?: boolean } = $props();
</script>

<svelte:element this={'arcdos-glass'} class="brand-mark" data-busy={busy ? 'true' : undefined} aria-hidden="true" />

<style>
  .brand-mark {
    display: block;
    flex: none;
    width: 2.45rem;
    aspect-ratio: 1;
    overflow: hidden;
    border-radius: 0.72rem;
    background: #141a29;
  }
</style>
