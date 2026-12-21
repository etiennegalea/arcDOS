import type { ThumbnailImage } from './thumbnail-frame';

const storeName = 'images';
const maxEntries = 512;
const maxImageBytes = 256 * 1024;
type ThumbnailKey = [workspaceId: string, entryId: string];
type CachedImage = ThumbnailImage & { revision: string; savedAt: number };

let database: Promise<IDBDatabase | null> | undefined;
export let thumbnailCacheGeneration = 0;

function openCache() {
  database ??= new Promise<IDBDatabase | null>((resolve) => {
    const request = indexedDB.open('arcdos-thumbnails', 1);
    request.onupgradeneeded = () => {
      request.result.createObjectStore(storeName).createIndex('savedAt', 'savedAt');
    };
    request.onblocked = () => resolve(null);
    request.onerror = () => resolve(null);
    request.onsuccess = () => {
      const connection = request.result;
      connection.onversionchange = () => {
        connection.close();
        database = undefined;
      };
      resolve(connection);
    };
  }).catch(() => null);
  return database;
}

export async function readThumbnail(key: ThumbnailKey, revision: string): Promise<ThumbnailImage | null> {
  const cache = await openCache();
  if (!cache) return null;
  try {
    return await new Promise<ThumbnailImage | null>((resolve) => {
      const request = cache.transaction(storeName).objectStore(storeName).get(key);
      request.onsuccess = () => {
        const image = request.result as CachedImage | undefined;
        resolve(image?.revision === revision ? image : null);
      };
      request.onerror = () => resolve(null);
    });
  } catch {
    return null;
  }
}

export async function writeThumbnail(
  key: ThumbnailKey,
  revision: string,
  image: ThumbnailImage,
  generation: number,
  signal: AbortSignal
) {
  if (image.blob.size > maxImageBytes) return;
  await updateCache((store) => {
    if (signal.aborted || generation !== thumbnailCacheGeneration) return;
    store.put({ ...image, revision, savedAt: Date.now() } satisfies CachedImage, key);
    const count = store.count();
    count.onsuccess = () => {
      let remaining = count.result - maxEntries;
      if (remaining <= 0) return;
      const oldest = store.index('savedAt').openKeyCursor();
      oldest.onsuccess = () => {
        const cursor = oldest.result;
        if (!cursor || remaining <= 0) return;
        store.delete(cursor.primaryKey);
        remaining--;
        cursor.continue();
      };
    };
  });
}

export async function clearThumbnailCache() {
  thumbnailCacheGeneration++;
  await updateCache((store) => { store.clear(); });
}

async function updateCache(update: (store: IDBObjectStore) => void) {
  const cache = await openCache();
  if (!cache) return;
  try {
    await new Promise<void>((resolve) => {
      const transaction = cache.transaction(storeName, 'readwrite');
      transaction.oncomplete = transaction.onabort = () => resolve();
      update(transaction.objectStore(storeName));
    });
  } catch {
    // Browsers can deny storage or evict it. Thumbnail rendering remains available.
  }
}
