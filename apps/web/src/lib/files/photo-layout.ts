import type { Entry } from '../gen/arcdos/files/v1/files_pb';

type PhotoDay = { date: Date | null; start: number; end: number };
type PhotoTile = { row: number; left: number; width: number };
type PhotoRow = { top: number; height: number; start: number; end: number };

export function photoDate(entry: Entry): Date | null {
  if (!entry.modifiedAt) return null;
  const date = new Date(Number(entry.modifiedAt.seconds) * 1_000);
  if (!Number.isFinite(date.getTime())) return null;
  date.setHours(0, 0, 0, 0);
  return date;
}

export function photoDays(entries: readonly Entry[]): PhotoDay[] {
  const days: PhotoDay[] = [];
  for (const [index, entry] of entries.entries()) {
    const date = photoDate(entry);
    const last = days.at(-1);
    if (last && last.date?.getTime() === date?.getTime()) last.end = index + 1;
    else days.push({ date, start: index, end: index + 1 });
  }
  return days;
}

export function layoutPhotos(days: readonly PhotoDay[], width: number, aspectAt: (index: number) => number) {
  const rows: PhotoRow[] = [];
  const tiles: PhotoTile[] = [];
  const markers: { date: Date | null; offset: number }[] = [];
  if (width <= 0) return { rows, tiles, markers, height: 0 };

  const gap = 4;
  const dayGap = 11;
  const goal = Math.min(196, Math.max(108, width * 0.3));
  let top = 0;

  for (const day of days) {
    markers.push({ date: day.date, offset: top });
    let start = day.start;
    let aspects: number[] = [];
    let sum = 0;

    function appendRow(justify: boolean) {
      const fitted = (width - (aspects.length - 1) * gap) / sum;
      const height = justify ? fitted : Math.min(fitted, goal);
      let left = 0;
      for (const aspect of aspects) {
        const tileWidth = height * aspect;
        tiles.push({ row: rows.length, left, width: tileWidth });
        left += tileWidth + gap;
      }
      rows.push({ top, height, start, end: start + aspects.length });
      start += aspects.length;
      top += height + gap;
      aspects = [];
      sum = 0;
    }

    for (let index = start; index < day.end; index++) {
      const aspect = aspectAt(index);
      const fitted = (width - aspects.length * gap) / (sum + aspect);
      if (aspects.length && fitted < goal) {
        const without = (width - (aspects.length - 1) * gap) / sum;
        if (fitted <= 0) appendRow(false);
        else if (without - goal < goal - fitted) appendRow(true);
      }
      aspects.push(aspect);
      sum += aspect;
      if (sum * goal + (aspects.length - 1) * gap >= width) appendRow(true);
    }
    if (aspects.length) appendRow(false);
    top += dayGap - gap;
  }
  return { rows, tiles, markers, height: Math.max(0, top - dayGap) };
}

export function photoRowAt(rows: readonly PhotoRow[], offset: number) {
  let first = 0;
  let last = rows.length - 1;
  while (first < last) {
    const middle = Math.ceil((first + last) / 2);
    if (rows[middle].top <= offset) first = middle;
    else last = middle - 1;
  }
  return first;
}
