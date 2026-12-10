import { BufferGeometry, CanvasTexture, Float32BufferAttribute, Points, PointsMaterial, Scene, SRGBColorSpace } from 'three';
import type { ContentLoader } from './preview';
import { loadThumbnailFrame, thumbnailMedia } from './thumbnail-frame';
import { colorGroup, groupColor, type ColorMode, type Point } from './vector-map';

export const thumbnailSize = 34;
export const thumbnailSlots = 32;
const cacheSize = 96;
const requestLimit = 3;

type Tile = {
  frame: HTMLCanvasElement;
  movie: boolean;
  texture: CanvasTexture<HTMLCanvasElement>;
  object: Points<BufferGeometry, PointsMaterial>;
  color?: string;
};

export function createVectorThumbnails(scene: Scene, redraw: () => void) {
  const geometry = new BufferGeometry().setAttribute('position', new Float32BufferAttribute([0, 0, 0], 3));
  const cache = new Map<string, Tile | null>();
  const pending = new Map<string, AbortController>();
  let visible = new Map<string, Point>();
  let visibleIds = new Set<string>();
  let load: ContentLoader | undefined;
  let colorMode: ColorMode = 'extension';
  let highlightedId: string | undefined;

  function display(tile: Tile, point: Point) {
    const color = point.id === highlightedId ? '#e5f0ff' : groupColor(colorGroup(point.file, colorMode));
    if (tile.color !== color) paintTile(tile, color);
    tile.object.position.set(...point.position);
    tile.object.visible = true;
    visibleIds.add(point.id);
  }

  function displayVisible() {
    for (const [key, point] of visible) {
      const tile = cache.get(key);
      if (tile) display(tile, point);
    }
  }

  function forget(key: string) {
    const tile = cache.get(key);
    if (tile) {
      scene.remove(tile.object);
      tile.object.material.dispose();
      tile.texture.dispose();
    }
    cache.delete(key);
  }

  function schedule() {
    if (!load) return;
    for (const [key, point] of visible) {
      if (pending.size >= requestLimit) break;
      if (cache.has(key) || pending.has(key) || !point.file.entry) continue;
      const entry = point.file.entry;
      const request = new AbortController();
      pending.set(key, request);
      void loadThumbnailFrame(entry, load, request.signal).catch(() => null).then((frame) => {
        if (request.signal.aborted) return;
        const tile = frame && makeTile(frame.image, thumbnailMedia(entry)?.kind === 'video', geometry);
        cache.set(key, tile);
        const current = visible.get(key);
        if (tile && current) {
          scene.add(tile.object);
          display(tile, current);
          redraw();
        }
        for (const cached of cache.keys()) {
          if (cache.size <= cacheSize) break;
          if (!visible.has(cached)) forget(cached);
        }
      }).finally(() => {
        if (pending.get(key) === request) pending.delete(key);
        schedule();
      });
    }
  }

  function show(points: Point[]) {
    const next = new Map(points.map((point) => [JSON.stringify([point.id, point.file.entry?.revision]), point]));
    const previousIds = visibleIds;
    for (const key of visible.keys()) {
      if (next.has(key)) continue;
      pending.get(key)?.abort();
      const tile = cache.get(key);
      if (tile) tile.object.visible = false;
    }
    visible = next;
    visibleIds = new Set();
    displayVisible();
    if (visibleIds.size !== previousIds.size || [...visibleIds].some((id) => !previousIds.has(id))) redraw();
    schedule();
  }

  function setLoader(next: ContentLoader | undefined) {
    if (load === next) return;
    load = next;
    for (const request of pending.values()) request.abort();
    pending.clear();
    for (const key of cache.keys()) forget(key);
    show([]);
  }

  return {
    show,
    setLoader,
    has: (id: string) => visibleIds.has(id),
    setColors(mode: ColorMode) {
      colorMode = mode;
      displayVisible();
    },
    setHighlighted(id: string | undefined) {
      if (highlightedId === id) return;
      highlightedId = id;
      displayVisible();
    },
    dispose() {
      setLoader(undefined);
      geometry.dispose();
    }
  };
}

function makeTile(frame: HTMLCanvasElement, movie: boolean, geometry: BufferGeometry): Tile {
  const image = document.createElement('canvas');
  image.width = image.height = 96;
  const texture = new CanvasTexture(image);
  texture.colorSpace = SRGBColorSpace;
  const object = new Points(geometry, new PointsMaterial({
    map: texture, size: thumbnailSize, sizeAttenuation: false, transparent: true, alphaTest: 0.25
  }));
  return { frame, movie, texture, object };
}

function paintTile(tile: Tile, color: string) {
  const { image } = tile.texture;
  const size = image.width;
  const context = image.getContext('2d')!;
  context.clearRect(0, 0, size, size);
  context.save();
  context.beginPath();
  context.roundRect(0, 0, size, size, 14);
  context.clip();
  context.fillStyle = color;
  context.fillRect(0, 0, size, size);
  context.beginPath();
  context.roundRect(4, 4, size - 8, size - 8, 10);
  context.clip();
  context.fillStyle = '#111b2c';
  context.fillRect(4, 4, size - 8, size - 8);
  const { width, height } = tile.frame;
  const side = Math.min(width, height);
  context.drawImage(tile.frame, (width - side) / 2, (height - side) / 2, side, side, 4, 4, size - 8, size - 8);
  if (tile.movie) {
    context.fillStyle = '#101827d9';
    context.fillRect(61, 58, 31, 34);
    context.fillStyle = '#fff';
    context.beginPath();
    context.moveTo(71, 66);
    context.lineTo(85, 75);
    context.lineTo(71, 84);
    context.fill();
  }
  context.restore();
  tile.color = color;
  tile.texture.needsUpdate = true;
}
