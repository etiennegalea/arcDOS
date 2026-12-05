import { VectorSpace, type VectorFile } from '../gen/arcdos/search/v1/search_pb';

export type ColorMode = 'extension' | 'tag';
export type Point = {
  file: VectorFile;
  id: string;
  space: string;
  position: [number, number, number];
};

export const spaceLabel = (space: VectorSpace | undefined) => space === VectorSpace.TEXT ? 'Text embeddings'
  : space === VectorSpace.IMAGE ? 'Image embeddings' : 'No embedding';

export function colorGroup(file: VectorFile, mode: ColorMode): string {
  if (mode === 'tag') return file.tags[0] ?? '';
  const name = file.entry?.name ?? '';
  const dot = name.lastIndexOf('.');
  return dot > 0 && dot < name.length - 1 ? name.slice(dot).toLowerCase() : '';
}

export const colorLabel = (group: string, mode: ColorMode) => group || (mode === 'tag' ? 'Untagged' : 'No extension');

function hash(value: string) {
  let result = 2166136261;
  for (const character of value) result = Math.imul(result ^ character.charCodeAt(0), 16777619);
  return result >>> 0;
}

export function groupColor(group: string): string {
  if (!group) return '#94a3b8';
  const value = hash(group);
  return `hsl(${value % 360}, ${68 + ((value >>> 9) % 14)}%, ${58 + ((value >>> 16) % 12)}%)`;
}

export function layoutFiles(files: VectorFile[]): Point[] {
  const groups = new Map<string, Point[]>();
  for (const file of files) {
    if (!file.entry) continue;
    const id = file.entry.entryId;
    const vector = file.position;
    const space = vector ? `${vector.space}/${vector.modelId}` : '';
    const position: Point['position'] = vector ? [vector.x, vector.y, vector.z] : unembeddedPosition(id);
    const point = { file, id, space, position };
    const existing = groups.get(space);
    if (existing) existing.push(point);
    else groups.set(space, [point]);
  }
  const ordered = [...groups].sort(([a], [b]) => Number(!a) - Number(!b) || a.localeCompare(b));
  return ordered.flatMap(([, points], index) => {
    const center = [0, 0, 0];
    for (const { position } of points) position.forEach((value, axis) => { center[axis] += value / points.length; });
    let radius = 0;
    for (const point of points) {
      point.position = [point.position[0] - center[0], point.position[1] - center[1], point.position[2] - center[2]];
      radius = Math.max(radius, Math.hypot(...point.position));
    }
    const offset = (index - (ordered.length - 1) / 2) * 2.45;
    const scale = 1 / (radius || 1);
    for (const point of points) {
      const [x, y, z] = point.position;
      point.position = [x * scale + offset, y * scale, z * scale];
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
