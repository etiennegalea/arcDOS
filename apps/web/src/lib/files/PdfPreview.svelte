<script lang="ts">
  import type { PDFDocumentProxy, RenderTask } from 'pdfjs-dist';
  import Icon from './Icon.svelte';
  import { loadPdfDocument } from './pdf-document';

  let { blob, name, fit = false, pageCount = $bindable(0) }: { blob: Blob; name: string; fit?: boolean; pageCount?: number } = $props();

  let pdf = $state.raw<PDFDocumentProxy>();
  let pageNumber = $state(1);
  let pageHost = $state<HTMLDivElement>();
  let height = $state(0);
  $effect(() => { pageCount = pdf?.numPages ?? 0; });
  let width = $state(0);
  let rendering = $state(true);
  let error = $state('');

  $effect(() => {
    const request = new AbortController();
    pdf = undefined;
    error = '';
    pageNumber = 1;
    void loadPdfDocument(blob, request.signal).then((document) => {
      if (!request.signal.aborted) pdf = document;
    }).catch(() => {
      if (!request.signal.aborted) error = 'Could not open this PDF. It may be damaged or password-protected.';
    });
    return () => request.abort();
  });

  $effect(() => {
    const document = pdf;
    const host = pageHost;
    const page = pageNumber;
    const availableWidth = width;
    const availableHeight = fit ? height : Infinity;
    if (!document || !host || !availableWidth || !availableHeight) return;
    let closed = false;
    let task: RenderTask | undefined;
    rendering = true;
    error = '';

    async function renderPage() {
      if (!document || !host) return;
      try {
        const source = await document.getPage(page);
        if (closed) return;
        const normal = source.getViewport({ scale: 1 });
        const scale = Math.min(availableWidth / normal.width, availableHeight / normal.height, 2);
        const ratio = Math.min(window.devicePixelRatio || 1, 2);
        const viewport = source.getViewport({
          scale: Math.min(scale * ratio, 2400 / Math.max(normal.width, normal.height))
        });
        const canvas = window.document.createElement('canvas');
        canvas.width = Math.ceil(viewport.width);
        canvas.height = Math.ceil(viewport.height);
        canvas.style.width = `${normal.width * scale}px`;
        canvas.style.maxWidth = '100%';
        canvas.style.height = 'auto';
        canvas.setAttribute('role', 'img');
        canvas.setAttribute('aria-label', `${name}, page ${page}`);
        task = source.render({ canvas, viewport });
        await task.promise;
        if (!closed) host.replaceChildren(canvas);
      } catch {
        if (!closed) error = 'Could not display this PDF page.';
      } finally {
        if (!closed) rendering = false;
      }
    }

    void renderPage();
    return () => {
      closed = true;
      task?.cancel();
    };
  });
</script>

<section class="pdf-preview" class:fit aria-label="PDF preview">
  {#if pdf && pdf.numPages > 1}
    <nav aria-label="PDF pages">
      <button type="button" aria-label="Previous PDF page" disabled={pageNumber === 1}
        onclick={() => { pageNumber--; }}><Icon name="chevron-left" size={18} /></button>
      <span aria-live="polite">{pageNumber} / {pdf.numPages}</span>
      <button type="button" aria-label="Next PDF page" disabled={pageNumber === pdf.numPages}
        onclick={() => { pageNumber++; }}><Icon name="chevron-right" size={18} /></button>
    </nav>
  {/if}
  {#if error}<p role="status">{error}</p>
  {:else if !pdf || rendering}<p role="status">Loading PDF page…</p>{/if}
  <div class="page-scroll"><div class="page" bind:this={pageHost} bind:clientHeight={height} bind:clientWidth={width}></div></div>
</section>

<style>
  .pdf-preview { display: flex; flex-direction: column; width: 100%; height: 100%; min-height: 0; color: var(--drive-text); background: var(--drive-panel); }
  nav { display: flex; align-items: center; justify-content: center; gap: .8rem; padding: .35rem; }
  nav button {
    display: grid; place-items: center; width: 2rem; height: 2rem; border: 1px solid var(--drive-border);
    border-radius: .35rem; background: var(--drive-surface); color: inherit; cursor: pointer;
  }
  nav button:disabled { opacity: .5; cursor: default; }
  .page-scroll { flex: 1; min-height: 0; overflow: auto; padding: .35rem; overscroll-behavior: contain; }
  .fit nav { display: var(--preview-pager, flex); order: 1; border-bottom: 1px solid var(--drive-border); padding: .12rem; font-size: .78rem; }
  .fit nav button { border: none; background: transparent; }
  .fit .page-scroll { background: var(--drive-bg); padding: 1rem; overflow: hidden; }
  .fit .page { height: 100%; place-items: center; grid-template: minmax(0, 1fr) / minmax(0, 1fr); }
  .fit .page :global(canvas) { box-shadow: 0 3px 12px #11292224; max-height: 100%; object-fit: contain; }
  .fit p { position: absolute; }
  @media (max-width: 760px) { .fit .page-scroll { padding: .5rem; } }
  .page { display: grid; justify-items: center; }
  p { margin: .6rem 1rem; text-align: center; }
</style>
