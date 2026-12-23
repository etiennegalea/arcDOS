import { BufferGeometry, CanvasTexture, Float32BufferAttribute, Points, PointsMaterial, Scene, SRGBColorSpace } from 'three';
import type { Entry } from '../gen/arcdos/files/v1/files_pb';
import type { FileClient } from './client';
import { cachedThumbnailFrame, thumbnailMedia } from './thumbnail-frame';
import { colorGroup, groupColor, type ColorMode, type Point } from './vector-map';

export const thumbnailSize = 34;
export const thumbnailSlots = 32;
const cacheSize = 96;
const requestLimit = 3;

type Tile = {
  frame: HTMLCanvasElement;
  movie: boolean;
  pdf: boolean;
  texture: CanvasTexture<HTMLCanvasElement>;
  object: Points<BufferGeometry, PointsMaterial>;
  color?: string;
  vaulted?: boolean;
};

export function createVectorThumbnails(scene: Scene, redraw: () => void) {
  const geometry = new BufferGeometry().setAttribute('position', new Float32BufferAttribute([0, 0, 0], 3));
  const cache = new Map<string, Tile | null>();
  const pending = new Map<string, AbortController>();
  let visible = new Map<string, Point>();
  let visibleIds = new Set<string>();
  let load: FileClient | undefined;
  let lightCanvas = false;
  let colorMode: ColorMode = 'extension';
  let legendGroup: string | undefined;
  let dimOthers = false;
  let highlightedId: string | undefined;

  function display(tile: Tile, point: Point) {
    const group = colorGroup(point.file, colorMode);
    const color = point.id === highlightedId ? '#e5f0ff' : groupColor(group, colorMode, lightCanvas);
    const vaulted = point.file.entry?.hidden === true;
    if (tile.color !== color || tile.vaulted !== vaulted) paintTile(tile, color, vaulted);
    tile.object.material.opacity = legendGroup !== undefined && legendGroup !== group ? 0.32 : dimOthers && point.id !== highlightedId ? 0.38 : 1;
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
      void cachedThumbnailFrame(entry, load, request.signal).catch(() => null).then((frame) => {
        if (request.signal.aborted) return;
        const tile = frame && makeTile(frame.image, entry, geometry);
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

  function setLoader(next: FileClient | undefined) {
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
    setColors(mode: ColorMode, light: boolean) {
      lightCanvas = light;
      colorMode = mode;
      displayVisible();
    },
    setHighlighted(id: string | undefined, dim: boolean, group?: string) {
      if (highlightedId === id && dimOthers === dim && legendGroup === group) return;
      legendGroup = group;
      dimOthers = dim;
      highlightedId = id;
      displayVisible();
    },
    dispose() {
      setLoader(undefined);
      geometry.dispose();
    }
  };
}

function makeTile(frame: HTMLCanvasElement, entry: Entry, geometry: BufferGeometry): Tile {
  const image = document.createElement('canvas');
  image.width = image.height = 96;
  const texture = new CanvasTexture(image);
  texture.colorSpace = SRGBColorSpace;
  const object = new Points(geometry, new PointsMaterial({
    map: texture, size: thumbnailSize, sizeAttenuation: false, transparent: true, alphaTest: 0.25
  }));
  const kind = thumbnailMedia(entry)?.kind;
  return { frame, movie: kind === 'video', pdf: kind === 'pdf', texture, object };
}

function paintTile(tile: Tile, color: string, vaulted: boolean) {
  const { image } = tile.texture;
  const size = image.width;
  const inset = vaulted ? 7 : 4;
  const width = size - 2 * inset;
  const context = image.getContext('2d')!;
  context.clearRect(0, 0, size, size);
  context.save();
  context.beginPath();
  context.roundRect(0, 0, size, size, 14);
  context.clip();
  context.fillStyle = color;
  context.fillRect(0, 0, size, size);
  if (vaulted) {
    context.beginPath();
    context.roundRect(2, 2, size - 4, size - 4, 12);
    context.clip();
    const gradient = context.createLinearGradient(0, 0, size, size);
    gradient.addColorStop(0, '#ffc4ea');
    gradient.addColorStop(1, '#bba2ff');
    context.fillStyle = gradient;
    context.fillRect(2, 2, size - 4, size - 4);
  }
  context.beginPath();
  context.roundRect(inset, inset, width, width, 14 - inset);
  context.clip();
  context.fillStyle = '#111b2c';
  context.fillRect(inset, inset, width, width);
  const { width: frameWidth, height: frameHeight } = tile.frame;
  if (tile.pdf) {
    const scale = width / Math.max(frameWidth, frameHeight);
    const pageWidth = frameWidth * scale;
    const pageHeight = frameHeight * scale;
    context.drawImage(tile.frame, (size - pageWidth) / 2, (size - pageHeight) / 2, pageWidth, pageHeight);
  } else {
    const side = Math.min(frameWidth, frameHeight);
    context.drawImage(tile.frame, (frameWidth - side) / 2, (frameHeight - side) / 2, side, side, inset, inset, width, width);
  }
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
  tile.vaulted = vaulted;
  tile.texture.needsUpdate = true;
}
