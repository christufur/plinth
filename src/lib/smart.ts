// Pure smart-playlist rules: no runes, so `bun test` can import them
import type { Track } from "./library.svelte";

export const FIELDS = ["title", "artist", "album", "year", "added", "duration", "favorite"] as const;
export const TEXT_OPS = ["contains", "is", "is not", "starts with"] as const;
export const NUM_OPS = ["is", "at least", "at most", "between"] as const;
export const ADDED_OPS = ["in the last", "before", "after"] as const;
export const SORTS = ["title", "artist", "album", "year", "added", "duration"] as const;

export type Field = (typeof FIELDS)[number];
export type TextOp = (typeof TEXT_OPS)[number];
export type NumOp = (typeof NUM_OPS)[number];
export type AddedOp = (typeof ADDED_OPS)[number];
export type Sort = (typeof SORTS)[number];

// one row of the rule editor. Numbers stay text here: "between" carries two values, and a half-typed
// box is no error, it just filters nothing yet
export type Rule = { field: Field; op: TextOp | NumOp | AddedOp; value: string; upper?: string };

export type SmartRules = {
  match: "all" | "any";
  rules: Rule[];
  // the first this many tracks, after sorting
  limit?: number;
  // library order when unset
  sort?: Sort;
};

export const isNumField = (f: Field) => f === "year" || f === "duration";
export const isAddedField = (f: Field) => f === "added";

// what "+ Add rule" starts from: a field with its usual operator and an empty box
export function newRule(field: Field = "artist"): Rule {
  const op = isAddedField(field) ? "in the last" : field === "favorite" ? "is" : isNumField(field) ? "at least" : "contains";
  return { field, op, value: "" };
}

// the texts a field is matched against; an artist rule reads the album artist too, so a compilation
// track still answers to the name on its cover
const texts = (t: Track, field: Field) =>
  field === "artist" ? [t.artist, t.album_artist] : field === "album" ? [t.album] : field === "title" ? [t.title] : [];

// a track without the tag has no number to compare; secs 0 is a file whose length could not be read
const numberAt = (t: Track, field: Field) => (field === "year" ? t.year : t.secs > 0 ? t.secs : null);

const num = (s: string | undefined) => {
  const n = Number.parseInt(s ?? "", 10);
  return Number.isFinite(n) ? n : null;
};

// a YYYY-MM-DD box as the unix second the day starts at; a blank or half-typed date filters nothing
const dayStart = (s: string | undefined) => {
  const d = Date.parse(`${s ?? ""}T00:00:00`);
  return Number.isFinite(d) ? Math.floor(d / 1000) : null;
};

// added 0 is a file whose date the backend could not read: it is in no added range
function matchesAdded(t: Track, rule: Rule, now: number): boolean {
  if (!t.added) return false;
  if (rule.op === "in the last") {
    const days = num(rule.value);
    // an empty box filters nothing yet
    return days === null || t.added >= now - days * 86_400;
  }
  const at = dayStart(rule.value);
  if (at === null) return true;
  // "after" is from the start of that day, "before" up to it, so the day named is on its own side
  return rule.op === "after" ? t.added >= at : t.added < at;
}

function matches(t: Track, rule: Rule, favorites: ReadonlySet<string> | undefined, now: number): boolean {
  if (rule.field === "favorite") {
    const fav = !!favorites?.has(t.path);
    return rule.op === "is not" ? !fav : fav;
  }
  if (isAddedField(rule.field)) return matchesAdded(t, rule, now);
  if (isNumField(rule.field)) {
    const at = numberAt(t, rule.field);
    // a missing year is in no year range
    if (at === null) return false;
    const lo = num(rule.value);
    // an empty box filters nothing yet
    if (lo === null) return true;
    if (rule.op === "is") return at === lo;
    if (rule.op === "at least") return at >= lo;
    if (rule.op === "at most") return at <= lo;
    const hi = num(rule.upper);
    // "between" with only the first box filled reads as "at least"
    if (hi === null) return at >= lo;
    return at >= Math.min(lo, hi) && at <= Math.max(lo, hi);
  }
  const needle = rule.value.trim().toLowerCase();
  if (!needle) return true;
  const vals = texts(t, rule.field)
    .filter((v): v is string => !!v)
    .map((v) => v.toLowerCase());
  if (rule.op === "contains") return vals.some((v) => v.includes(needle));
  if (rule.op === "starts with") return vals.some((v) => v.startsWith(needle));
  if (rule.op === "is not") return !vals.some((v) => v === needle);
  // "is"
  return vals.some((v) => v === needle);
}

// "added" is the one sort that reads backwards: newest first is the only useful order for it, so the
// dates are negated and the plain ascending compare below puts the latest on top
const newestFirst = (t: Track) => (t.added ? -t.added : null);

// what a sort orders by; untagged values return null and go last
function keyOf(by: Sort): (t: Track) => string | number | null {
  if (by === "title") return (t) => t.title.toLowerCase();
  if (by === "artist") return (t) => (t.album_artist ?? t.artist ?? "").toLowerCase();
  if (by === "album") return (t) => (t.album ?? "").toLowerCase();
  if (by === "year") return (t) => t.year;
  if (by === "added") return newestFirst;
  // a length that could not be read sorts with the untagged
  return (t) => (t.secs > 0 ? t.secs : null);
}

function compare(key: (t: Track) => string | number | null, a: Track, b: Track) {
  const x = key(a);
  const y = key(b);
  if (x === y) return 0;
  // untagged last, either direction
  if (x === null || x === "") return 1;
  if (y === null || y === "") return -1;
  return typeof x === "string" ? x.localeCompare(y as string) : x - (y as number);
}

// the tracks a smart playlist holds right now: the rules run over the library, so it follows rescans
// and tag edits by itself. No rules (or a blank row) filters nothing out. `now` (unix seconds) is a
// parameter so "in the last" reads the same in a test as it does in the app
export function smartTracks(
  rules: SmartRules | undefined,
  tracks: Track[],
  favorites?: ReadonlySet<string>,
  now = Math.floor(Date.now() / 1000),
): Track[] {
  if (!rules) return [...tracks];
  const kept = rules.rules.length
    ? tracks.filter((t) =>
        rules.match === "any"
          ? rules.rules.some((r) => matches(t, r, favorites, now))
          : rules.rules.every((r) => matches(t, r, favorites, now)),
      )
    : [...tracks];
  const by = rules.sort;
  const sorted = by ? kept.sort((a, b) => compare(keyOf(by), a, b)) : kept;
  return rules.limit && rules.limit > 0 ? sorted.slice(0, rules.limit) : sorted;
}
