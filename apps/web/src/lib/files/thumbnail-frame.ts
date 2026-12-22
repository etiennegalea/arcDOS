import { EntryKind, type Entry } from '../gen/arcdos/files/v1/files_pb';
import { contentTag, rpcOptions, type FileClient } from './client';
import { openMediaStream } from './media';
import { loadPreview, previewMedia, type ContentLoader } from './preview';
import { readThumbnail, thumbnailCacheGeneration, writeThumbnail } from './thumbnail-cache';

const videoBudget = 8 * 1024 * 1024;
const videoRangeSize = 1024n * 1024n;
export type GifPlayback = 'always' | 'hover' | 'off';
export const gifPreference = 'arcdos.gif-playback';
export const isGif = (name: string) => /\.gif$/i.test(name);
export type ThumbnailImage = { blob: Blob; aspectRatio: number };

export function thumbnailMedia(entry: Entry) {
  if (entry.kind !== EntryKind.FILE || entry.trashed) return;
  const media = previewMedia(entry.name);
  if (media?.kind === 'video' || media?.kind === 'image' ||
      (media?.kind === 'pdf' && entry.sizeBytes <= BigInt(media.limit))) return media;
}

export async function cachedThumbnail(entry: Entry, client: FileClient, signal: AbortSignal): Promise<ThumbnailImage | null> {
  const media = thumbnailMedia(entry);
  if (!media) return null;
  const generation = thumbnailCacheGeneration;
  const key: [string, string] = [client.workspaceId, entry.entryId];

  async function stillVisible() {
    const { entry: current } = await client.files.getEntry({ entryId: entry.entryId }, rpcOptions(signal));
    signal.throwIfAborted();
    return current?.revision === entry.revision && !current.hidden && !current.trashed;
  }

  if (!entry.hidden && entry.revision) {
    const cached = await readThumbnail(key, entry.revision);
    signal.throwIfAborted();
    if (cached) return await stillVisible() ? cached : null;
  }

  let verified = false;
  let thumbnail: ThumbnailImage | null = null;
  if (media.kind === 'image' && media.type !== 'image/avif') {
    for (let attempt = 0; attempt < 4; attempt++) {
      const response = await client.thumbnail(entry.entryId, signal);
      if (response.ok && response.headers.get('content-type') === 'image/webp') {
        const revision = response.headers.get('x-arcdos-source-revision');
        if (revision !== null && revision !== entry.revision) {
          await response.body?.cancel();
          return null;
        }
        const blob = await response.blob();
        const bitmap = await createImageBitmap(blob);
        thumbnail = { blob, aspectRatio: bitmap.width / bitmap.height };
        bitmap.close();
        verified = revision === entry.revision;
        break;
      }
      await response.body?.cancel();
      if (response.status === 401 || response.status === 403) return null;
      if (response.status !== 429 && response.status < 500) break;
      // Busy generators must not cause a storm of original-image downloads.
      if (attempt === 3) return null;
      await retryThumbnail(200 * 2 ** attempt, signal);
    }
  }

  if (!thumbnail) {
    if (media.kind === 'image' && entry.sizeBytes > BigInt(media.limit)) return null;
    const expected = contentTag(entry.revision);
    verified = true;
    thumbnail = await loadThumbnail(entry, async (id, options) => {
      const response = await client.content(id, options);
      if (response.ok) {
        const tag = response.headers.get('etag');
        if (tag !== null && tag !== expected) {
          await response.body?.cancel();
          throw new Error('The file changed while loading its thumbnail.');
        }
        verified &&= tag === expected;
      }
      return response;
    }, signal);
  }

  signal.throwIfAborted();
  if (thumbnail && verified && !entry.hidden && entry.revision) {
    if (!await stillVisible()) return null;
    await writeThumbnail(key, entry.revision, thumbnail, generation, signal);
  }
  signal.throwIfAborted();
  return thumbnail;
}

function retryThumbnail(delay: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    signal.throwIfAborted();
    const timer = setTimeout(() => {
      signal.removeEventListener('abort', cancel);
      resolve();
    }, delay);
    function cancel() {
      clearTimeout(timer);
      reject(signal.reason);
    }
    signal.addEventListener('abort', cancel, { once: true });
  });
}

export async function cachedThumbnailFrame(entry: Entry, client: FileClient, signal: AbortSignal) {
  const thumbnail = await cachedThumbnail(entry, client, signal);
  if (!thumbnail) return null;
  const bitmap = await createImageBitmap(thumbnail.blob);
  try {
    signal.throwIfAborted();
    return resizeFrame(bitmap, bitmap.width, bitmap.height, 192);
  } finally {
    bitmap.close();
  }
}

export async function stillGif(blob: Blob): Promise<Blob | null> {
  const bitmap = await createImageBitmap(blob);
  try {
    const frame = resizeFrame(bitmap, bitmap.width, bitmap.height, 1600);
    return frame ? await new Promise((resolve) => frame.image.toBlob(resolve, 'image/webp', .9)) : null;
  } finally {
    bitmap.close();
  }
}

export async function loadThumbnailFrame(entry: Entry, load: ContentLoader, requestSignal: AbortSignal, resolution = 192) {
  const media = thumbnailMedia(entry);
  if (!media) return null;
  const signal = AbortSignal.any([requestSignal, AbortSignal.timeout(8_000)]);
  signal.throwIfAborted();
  if (media.kind === 'video') return videoFrame(entry, media.type, load, signal, resolution);

  const preview = await loadPreview(entry, load, signal);
  if (preview.kind === 'pdf') return pdfFrame(preview.blob, signal, resolution);
  if (preview.kind !== 'image') return null;
  const bitmap = await createImageBitmap(preview.blob);
  try {
    signal.throwIfAborted();
    return resizeFrame(bitmap, bitmap.width, bitmap.height, resolution);
  } finally {
    bitmap.close();
  }
}

export async function loadThumbnail(entry: Entry, load: ContentLoader, signal: AbortSignal): Promise<ThumbnailImage | null> {
  const frame = await loadThumbnailFrame(entry, load, signal, 384);
  signal.throwIfAborted();
  if (!frame) return null;
  const blob = await new Promise<Blob | null>((resolve) => frame.image.toBlob(resolve, 'image/webp', 0.87));
  return blob ? { blob, aspectRatio: frame.aspectRatio } : null;
}

async function pdfFrame(blob: Blob, signal: AbortSignal, resolution: number) {
  const { loadPdfDocument } = await import('./pdf-document');
  const lifetime = new AbortController();
  try {
    const pdf = await loadPdfDocument(blob, AbortSignal.any([signal, lifetime.signal]));
    const page = await pdf.getPage(1);
    signal.throwIfAborted();
    const { width, height } = page.getViewport({ scale: 1 });
    const longestEdge = Math.max(width, height);
    if (width <= 0 || height <= 0 || !Number.isFinite(longestEdge)) return null;
    const viewport = page.getViewport({ scale: resolution / longestEdge });
    const canvas = document.createElement('canvas');
    canvas.width = Math.max(1, Math.min(resolution, Math.ceil(viewport.width)));
    canvas.height = Math.max(1, Math.min(resolution, Math.ceil(viewport.height)));
    await page.render({ canvas, viewport, background: '#fff' }).promise;
    signal.throwIfAborted();
    return { image: canvas, aspectRatio: width / height };
  } finally {
    lifetime.abort();
  }
}

export async function boundedVideoSource(entry: Entry, type: string, load: ContentLoader, video: HTMLVideoElement, signal: AbortSignal) {
  // A QuickTime file can carry the same video as MP4 even when the browser rejects its MIME type.
  const playbackType = type === 'video/quicktime' && !video.canPlayType(type) ? 'video/mp4' : type;
  const large = entry.sizeBytes > BigInt(videoBudget);
  const boundedLoad = withinVideoBudget(load, large);
  if (large) return openMediaStream(entry.entryId, playbackType, boundedLoad, signal);

  const preview = await loadPreview(entry, boundedLoad, signal);
  signal.throwIfAborted();
  if (preview.kind !== 'video') return null;
  const blob = preview.blob.type === playbackType
    ? preview.blob : preview.blob.slice(0, preview.blob.size, playbackType);
  const url = URL.createObjectURL(blob);
  signal.addEventListener('abort', () => URL.revokeObjectURL(url), { once: true });
  return url;
}

async function videoFrame(entry: Entry, type: string, load: ContentLoader, signal: AbortSignal, resolution: number) {
  const video = document.createElement('video');
  video.preload = 'auto';
  video.muted = true;
  video.playsInline = true;

  const stream = new AbortController();
  try {
    const url = await boundedVideoSource(entry, type, load, video, AbortSignal.any([signal, stream.signal]));
    signal.throwIfAborted();
    if (!url) return null;

    const listeners = new AbortController();
    let seek: ReturnType<typeof setTimeout> | undefined;
    try {
      await new Promise<void>((resolve, reject) => {
        const options = { once: true, signal: listeners.signal };
        const frameReady = () => {
          if (!video.seeking && video.readyState >= HTMLMediaElement.HAVE_CURRENT_DATA) resolve();
        };
        signal.throwIfAborted();
        signal.addEventListener('abort', () => reject(signal.reason), options);
        video.addEventListener('error', () => reject(new Error('Could not decode a movie thumbnail.')), options);
        const frameEvents = { signal: listeners.signal };
        video.addEventListener('loadeddata', frameReady, frameEvents);
        video.addEventListener('seeked', frameReady, frameEvents);
        video.addEventListener('canplay', frameReady, frameEvents);
        video.addEventListener('loadedmetadata', () => {
          seek = setTimeout(() => {
            if (video.readyState < HTMLMediaElement.HAVE_CURRENT_DATA && video.duration > 0) {
              video.currentTime = Math.min(0.1, video.duration / 2);
            }
          }, 500);
        }, options);
        video.src = url;
      });
      signal.throwIfAborted();
      return resizeFrame(video, video.videoWidth, video.videoHeight, resolution);
    } finally {
      listeners.abort();
      clearTimeout(seek);
    }
  } finally {
    stream.abort();
    video.removeAttribute('src');
    video.load();
  }
}

function withinVideoBudget(load: ContentLoader, large: boolean): ContentLoader {
  let remaining = videoBudget;
  return async (id, options) => {
    if (remaining <= 0) throw new Error('Video preview byte limit reached.');
    if (large) {
      const headers = new Headers(options?.headers);
      const range = /^bytes=(\d+)-(\d*)$/i.exec(headers.get('Range') ?? 'bytes=0-');
      if (range) {
        const start = BigInt(range[1]);
        const limit = start + videoRangeSize - 1n;
        if (!range[2] || BigInt(range[2]) > limit) headers.set('Range', `bytes=${start}-${limit}`);
      }
      options = { ...options, headers };
    }
    const response = await load(id, options);
    if (!response.ok || !response.body) return response;
    const body = response.body.pipeThrough(new TransformStream<Uint8Array, Uint8Array>({
      transform(chunk, controller) {
        remaining -= chunk.byteLength;
        if (remaining >= 0) controller.enqueue(chunk);
        else controller.error(new Error('Video preview byte limit reached.'));
      }
    }));
    return new Response(body, response);
  };
}

function resizeFrame(source: CanvasImageSource, width: number, height: number, resolution: number) {
  if (!width || !height) return null;
  const scale = Math.min(1, resolution / Math.max(width, height));
  const frame = document.createElement('canvas');
  frame.width = Math.max(1, Math.round(width * scale));
  frame.height = Math.max(1, Math.round(height * scale));
  const context = frame.getContext('2d');
  if (!context) return null;
  context.drawImage(source, 0, 0, frame.width, frame.height);
  return { image: frame, aspectRatio: width / height };
}
