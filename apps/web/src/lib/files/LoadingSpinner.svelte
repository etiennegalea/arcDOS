<script lang="ts">
  let { label }: { label: string } = $props();
</script>

<span class="spinner" role="status" aria-label={label}></span>

<style>
  .spinner {
    display: inline-block;
    box-sizing: border-box;
    width: 1.15rem;
    height: 1.15rem;
    border: 2px solid var(--drive-border, #dfe7de);
    border-top-color: var(--drive-accent, #3b6e52);
    border-radius: 50%;
    animation: spin 700ms linear infinite;
  }
  @keyframes spin { to { transform: rotate(1turn); } }
  @media (prefers-reduced-motion: reduce) { .spinner { animation: none; } }
</style>
