import { VectorSpace, type VectorFile } from '../gen/arcdos/search/v1/search_pb';
import { fileType } from './file-types';

export const colorModes = [
  { id: 'extension', label: 'File extension' },
  { id: 'type', label: 'File type' },
  { id: 'tag', label: 'Tag' }
] as const;
export type ColorMode = (typeof colorModes)[number]['id'] | 'topic';
type VectorEntry = Pick<VectorFile, 'entry' | 'path' | 'tags' | 'position'>
  & Partial<Pick<VectorFile, 'imageTopic' | 'imageTopicManual' | 'supportsImageTopic'>>;
export type Point = {
  file: VectorEntry;
  id: string;
  space: string;
  position: [number, number, number];
};
export type Connection = [Point, Point];

export function parentPath(path: string) {
  const parent = path.slice(0, Math.max(0, path.lastIndexOf('/')));
  return parent.startsWith('/') ? parent : '/' + parent;
}

export const spaceLabel = (space: VectorSpace | undefined) => space === VectorSpace.TEXT ? 'Text embeddings'
  : space === VectorSpace.IMAGE ? 'Image embeddings' : 'No embedding';

export const supportsImageTopic = (file: VectorEntry) =>
  file.supportsImageTopic || file.position?.space === VectorSpace.IMAGE;

export function colorGroup(file: VectorEntry, mode: ColorMode): string {
  if (mode === 'topic') return file.imageTopic ?? '';
  if (mode === 'tag') return file.tags[0] ?? '';
  const name = file.entry?.name ?? '';
  const dot = name.lastIndexOf('.');
  const extension = dot > 0 && dot < name.length - 1 ? name.slice(dot).toLowerCase() : '';
  if (mode === 'type') {
    if (['.csv', '.tsv', '.xls', '.xlsx', '.ods'].includes(extension)) return 'Data';
    if (['.geojson', '.gpx', '.kml', '.kmz'].includes(extension)) return 'Maps';
    return fileType(extension.slice(1));
  }
  return extension;
}

export const colorLabel = (group: string, mode: ColorMode) =>
  group || (mode === 'topic' ? 'Unclassified' : mode === 'tag' ? 'Untagged' : 'No extension');

function hash(value: string) {
  let result = 2166136261;
  for (const character of value) result = Math.imul(result ^ character.charCodeAt(0), 16777619);
  return result >>> 0;
}

const typePalette = new Map([
  ['Documents', '#ffc16f'], ['Data', '#80dbc5'], ['Audio', '#a5acff'], ['Maps', '#ef97bf']
]);

const lightTypePalette = new Map([
  ['Documents', '#d98c21'], ['Data', '#209c8a'], ['Audio', '#7971d8'], ['Maps', '#ce5d94']
]);

export function groupColor(group: string, mode?: ColorMode, light = false): string {
  const preset = mode === 'type' && (light ? lightTypePalette : typePalette).get(group);
  if (preset) return preset;
  if (!group) return '#94a3b8';
  const value = hash(group);
  return `hsl(${value % 360}, ${68 + ((value >>> 9) % 14)}%, ${58 + ((value >>> 16) % 12)}%)`;
}

export function layoutFiles(files: VectorEntry[], topics = false): Point[] {
  const groups = new Map<string, Point[]>();
  for (const file of files) {
    if (!file.entry) continue;
    const vector = file.position;
    if (topics && !supportsImageTopic(file)) continue;
    const id = file.entry.entryId;
    const space = topics ? colorGroup(file, 'topic') : vector ? `${vector.space}/${vector.modelId}` : '';
    const position: Point['position'] = vector ? [vector.x, vector.y, vector.z] : unembeddedPosition(id);
    const point = { file, id, space, position };
    const existing = groups.get(space);
    if (existing) existing.push(point);
    else groups.set(space, [point]);
  }
  const ordered = [...groups].sort(([a], [b]) => Number(!a) - Number(!b) || a.localeCompare(b));
  const columns = Math.max(1, topics ? Math.ceil(Math.sqrt(ordered.length)) : ordered.length);
  const rows = Math.ceil(ordered.length / columns);
  return ordered.flatMap(([, points], index) => {
    const center = [0, 0, 0];
    for (const { position } of points) position.forEach((value, axis) => { center[axis] += value / points.length; });
    let radius = 0;
    for (const point of points) {
      point.position = [point.position[0] - center[0], point.position[1] - center[1], point.position[2] - center[2]];
      radius = Math.max(radius, Math.hypot(...point.position));
    }
    const column = index % columns;
    const row = Math.floor(index / columns);
    const offsetX = (column - (columns - 1) / 2) * 2.45;
    const offsetY = ((rows - 1) / 2 - row) * 2.45;
    const scale = 1 / (radius || 1);
    for (const point of points) {
      const [x, y, z] = point.position;
      point.position = [x * scale + offsetX, y * scale + offsetY, z * scale];
    }
    return points;
  });
}

function unembeddedPosition(id: string): Point['position'] {
  const azimuth = hash(`${id}/angle`) / 2 ** 32 * 2 * Math.PI;
  const y = hash(`${id}/height`) / 2 ** 32 * 2 - 1;
  const radius = Math.cbrt(hash(`${id}/radius`) / 2 ** 32);
  const horizontal = radius * Math.sqrt(1 - y * y);
  return [horizontal * Math.cos(azimuth), y * radius, horizontal * Math.sin(azimuth)];
}

export function projectedNeighbors(points: Point[], source: Point): Point[] {
  if (!source.space) return [];
  const nearest: { point: Point; distance: number }[] = [];
  const [x, y, z] = source.position;
  for (const point of points) {
    if (point.space !== source.space || point.id === source.id) continue;
    const [a, b, c] = point.position;
    const distance = (x - a) ** 2 + (y - b) ** 2 + (z - c) ** 2;
    if (nearest.length === 5 && distance >= nearest[4].distance) continue;
    const index = nearest.findIndex((neighbor) => distance < neighbor.distance);
    nearest.splice(index < 0 ? nearest.length : index, 0, { point, distance });
    if (nearest.length > 5) nearest.pop();
  }
  return nearest.map(({ point }) => point);
}

export type ProjectedPoint = Pick<Point, 'id' | 'space' | 'position'>;

type SpatialNode<P> = {
  point: P;
  axis: number;
  left?: SpatialNode<P>;
  right?: SpatialNode<P>;
};

export function projectedConnections<P extends ProjectedPoint>(points: readonly P[]): [P, P][] {
  const groups = new Map<string, P[]>();
  for (const point of points) {
    if (!point.space) continue;
    const group = groups.get(point.space);
    if (group) group.push(point);
    else groups.set(point.space, [point]);
  }

  const connections: [P, P][] = [];
  for (const group of groups.values()) {
    if (group.length < 2) continue;
    const tree = spatialTree(group);
    const neighbors = new Map<P, P>();
    for (const point of group) {
      const nearest: { point?: P; distance: number } = { distance: Infinity };
      findNearest(tree, point, nearest);
      if (nearest.point) neighbors.set(point, nearest.point);
    }
    for (const [source, target] of neighbors) {
      if (neighbors.get(target) !== source || source.id < target.id) connections.push([source, target]);
    }
  }
  return connections;
}

function spatialTree<P extends ProjectedPoint>(points: P[]): SpatialNode<P> | undefined {
  if (!points.length) return undefined;
  if (points.length === 1) return { point: points[0], axis: 0 };
  // Splitting on a flat axis forces searches down both branches of a dense group.
  const min = [Infinity, Infinity, Infinity];
  const max = [-Infinity, -Infinity, -Infinity];
  for (const { position } of points) {
    for (let axis = 0; axis < 3; axis++) {
      min[axis] = Math.min(min[axis], position[axis]);
      max[axis] = Math.max(max[axis], position[axis]);
    }
  }
  let axis = 0;
  for (let candidate = 1; candidate < 3; candidate++) {
    if (max[candidate] - min[candidate] > max[axis] - min[axis]) axis = candidate;
  }
  points.sort((a, b) => a.position[axis] - b.position[axis]);
  const middle = Math.floor(points.length / 2);
  return { point: points[middle], axis,
    left: spatialTree(points.slice(0, middle)),
    right: spatialTree(points.slice(middle + 1)) };
}

function findNearest<P extends ProjectedPoint>(node: SpatialNode<P> | undefined, source: P, nearest: { point?: P; distance: number }) {
  if (!node) return;
  const { point, axis, left, right } = node;
  const [x, y, z] = source.position;
  const [a, b, c] = point.position;
  const distance = (x - a) ** 2 + (y - b) ** 2 + (z - c) ** 2;
  if (point !== source && distance < nearest.distance) {
    nearest.point = point;
    nearest.distance = distance;
  }
  const offset = source.position[axis] - point.position[axis];
  findNearest(offset < 0 ? left : right, source, nearest);
  if (offset ** 2 < nearest.distance) findNearest(offset < 0 ? right : left, source, nearest);
}
