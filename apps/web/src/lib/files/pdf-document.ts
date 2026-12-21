import workerUrl from 'pdfjs-dist/build/pdf.worker.min.mjs?url';

export async function loadPdfDocument(source: Blob, signal: AbortSignal) {
  const [library, data] = await Promise.all([import('pdfjs-dist'), source.arrayBuffer()]);
  signal.throwIfAborted();
  library.GlobalWorkerOptions.workerSrc = workerUrl;
  const task = library.getDocument({
    data,
    enableXfa: false,
    maxImageSize: 24_000_000,
    canvasMaxAreaInBytes: 96_000_000,
    useWasm: false
  });
  const close = () => { void task.destroy().catch(() => undefined); };
  signal.addEventListener('abort', close, { once: true });
  try {
    return await task.promise;
  } catch (error) {
    if (!signal.aborted) {
      signal.removeEventListener('abort', close);
      close();
    }
    throw error;
  }
}
