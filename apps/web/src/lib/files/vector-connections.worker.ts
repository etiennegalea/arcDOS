import { projectedConnections, type ProjectedPoint } from './vector-map';

export type IndexedPoint = ProjectedPoint & { index: number };

globalThis.addEventListener('message', ({ data }: MessageEvent<IndexedPoint[]>) => {
  const connections = projectedConnections(data);
  const indices = new Uint32Array(connections.length * 2);
  connections.forEach(([source, target], index) => {
    indices[index * 2] = source.index;
    indices[index * 2 + 1] = target.index;
  });
  globalThis.postMessage(indices, { transfer: [indices.buffer] });
});
