// LRC time tags: [mm:ss], [mm:ss.xx] or [mm:ss.xxx]; a line can carry several, one per repeat
const TIME = /\[(\d+):(\d{1,2})(?:[.:](\d{1,3}))?\]/g;

export type Line = { time: number; text: string };

/** A synced lyrics sheet as sorted lines. Metadata tags ([ar:..], [offset:..]) and blank text drop out. */
export function parseLrc(text: string): Line[] {
  const lines: Line[] = [];
  for (const raw of text.split(/\r?\n/)) {
    const times: number[] = [];
    TIME.lastIndex = 0;
    for (let m = TIME.exec(raw); m; m = TIME.exec(raw)) {
      // two digits are hundredths, three are milliseconds
      const frac = m[3] ? Number(m[3].padEnd(3, "0")) / 1000 : 0;
      times.push(Number(m[1]) * 60 + Number(m[2]) + frac);
    }
    if (!times.length) continue;
    const body = raw.replace(TIME, "").trim();
    // an instrumental gap, not a line to show
    if (!body) continue;
    for (const time of times) lines.push({ time, text: body });
  }
  return lines.sort((a, b) => a.time - b.time);
}

/** Index of the line playing at `pos`, or -1 before the first one. */
export function lineAt(lines: Line[], pos: number): number {
  let lo = 0;
  let hi = lines.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if (lines[mid].time <= pos) {
      found = mid;
      lo = mid + 1;
    } else hi = mid - 1;
  }
  return found;
}
