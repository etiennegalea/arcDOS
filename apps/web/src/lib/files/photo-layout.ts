import type { Entry } from '../gen/arcdos/files/v1/files_pb';

export type PhotoEntry = { entry: Entry; date: Date | null };
export type PhotoDay = { date: Date | null; start: number; end: number };

type PhotoTile = { row: number; left: number; width: number };
type PhotoRow = { top: number; height: number; start: number; end: number; day?: PhotoDay & { top: number } };
const dayHeaderHeight = 38;
const dayFormat = new Intl.DateTimeFormat(undefined, { dateStyle: 'long', timeZone: 'UTC' });

export function photoDate(entry: Entry, captureDate: string): Date | null {
  // Store calendar days at UTC midnight so formatting cannot move a captured day across time zones.
  if (/^\d{4}-\d{2}-\d{2}$/.test(captureDate)) {
    const captured = new Date(`${captureDate}T00:00:00Z`);
    if (Number.isFinite(captured.getTime()) && captured.toISOString().slice(0, 10) === captureDate) return captured;
  }
  if (!entry.modifiedAt) return null;
  const modified = new Date(Number(entry.modifiedAt.seconds) * 1_000);
  if (!Number.isFinite(modified.getTime())) return null;
  const day = new Date(0);
  day.setUTCFullYear(modified.getFullYear(), modified.getMonth(), modified.getDate());
  return day;
}

export function formatPhotoDate(day: Date | null) {
  return day ? dayFormat.format(day) : 'Date unknown';
}

export function photoDays(entries: readonly Entry[], dates: ReadonlyMap<string, Date | null>): PhotoDay[] {
  const days: PhotoDay[] = [];
  for (const [index, entry] of entries.entries()) {
    const date = dates.get(entry.entryId) ?? null;
    const last = days.at(-1);
    if (last && last.date?.getTime() === date?.getTime()) last.end = index + 1;
    else days.push({ date, start: index, end: index + 1 });
  }
  return days;
}

export function layoutPhotos(days: readonly PhotoDay[], width: number, aspectAt: (index: number) => number | undefined, listRowHeight?: number) {
  const rows: PhotoRow[] = [];
  const tiles: PhotoTile[] = [];
  const markers: { date: Date | null; offset: number }[] = [];
  function finish(nextIndex: number) {
    const last = rows.at(-1);
    return { rows, tiles, markers, nextIndex, height: last ? last.top + last.height : 0 };
  }
  if (width <= 0) return finish(0);

  const dayGap = 11;
  const goal = Math.min(196, Math.max(108, width * 0.3));
  let top = 0;

  for (const day of days) {
    const header = { ...day, top };
    top += dayHeaderHeight;
    if (listRowHeight !== undefined) {
      markers.push({ date: day.date, offset: header.top });
      for (let index = day.start; index < day.end; index++) {
        tiles.push({ row: rows.length, left: 0, width });
        rows.push({ top, height: listRowHeight, start: index, end: index + 1, day: index === day.start ? header : undefined });
        top += listRowHeight;
      }
      top += dayGap;
      continue;
    }

    let start = day.start;
    let aspects: number[] = [];
    let sum = 0;

    function appendRow(justify: boolean) {
      const fitted = width / sum;
      const height = justify ? fitted : Math.min(fitted, goal);
      let left = 0;
      for (const aspect of aspects) {
        const tileWidth = height * aspect;
        tiles.push({ row: rows.length, left, width: tileWidth });
        left += tileWidth;
      }
      if (start === day.start) markers.push({ date: day.date, offset: header.top });
      rows.push({ top, height, start, end: start + aspects.length, day: start === day.start ? header : undefined });
      start += aspects.length;
      top += height;
      aspects = [];
      sum = 0;
    }

    for (let index = start; index < day.end; index++) {
      const aspect = aspectAt(index);
      // The next ratio can change the row break. Keep the unfinished row off the canvas.
      if (aspect === undefined) return finish(index);
      const fitted = width / (sum + aspect);
      if (aspects.length && fitted < goal) {
        const without = width / sum;
        if (without - goal < goal - fitted) appendRow(true);
      }
      aspects.push(aspect);
      sum += aspect;
      if (sum * goal >= width) appendRow(true);
    }
    if (aspects.length) appendRow(false);
    top += dayGap;
  }
  return finish(tiles.length);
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
