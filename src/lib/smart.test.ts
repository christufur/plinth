// @ts-expect-error bun's built-in test module; run with `bun test src/lib` (no @types/bun installed)
import { describe, expect, test } from "bun:test";
import { smartTracks, type Rule, type SmartRules } from "./smart";

const t = (title: string, extra: Partial<Parameters<typeof smartTracks>[1][number]> = {}) => ({
  path: `${title}.mp3`,
  title,
  artist: null as string | null,
  album_artist: null as string | null,
  album: null as string | null,
  track_no: null,
  disc: null,
  year: null as number | null,
  secs: 0,
  added: 0,
  ...extra,
});

const lib = [
  t("Blue", { artist: "Joni Mitchell", album: "Blue", year: 1971, secs: 180 }),
  t("A Case of You", { artist: "Joni Mitchell", album: "Blue", year: 1971, secs: 260 }),
  t("So What", { artist: "Miles Davis", album_artist: "Miles Davis", album: "Kind of Blue", year: 1959, secs: 545 }),
  t("Untagged"),
];

const rules = (rs: Rule[], more: Partial<SmartRules> = {}): SmartRules => ({ match: "all", rules: rs, ...more });
const rule = (field: Rule["field"], op: Rule["op"], value = "", upper?: string): Rule => ({ field, op, value, upper });
const titles = (ts: { title: string }[]) => ts.map((x) => x.title);

describe("text rules", () => {
  test("contains ignores case", () => {
    expect(titles(smartTracks(rules([rule("title", "contains", "BLUE")]), lib))).toEqual(["Blue"]);
    expect(titles(smartTracks(rules([rule("album", "contains", "blue")]), lib))).toEqual(["Blue", "A Case of You", "So What"]);
  });
  test("is matches the whole tag, not part of it", () => {
    expect(titles(smartTracks(rules([rule("title", "is", "blue")]), lib))).toEqual(["Blue"]);
  });
  test("is not keeps the tracks whose tag differs", () => {
    expect(titles(smartTracks(rules([rule("title", "is not", "blue")]), lib))).toEqual(["A Case of You", "So What", "Untagged"]);
  });
  test("starts with reads from the front", () => {
    expect(titles(smartTracks(rules([rule("title", "starts with", "a c")]), lib))).toEqual(["A Case of You"]);
  });
  test("artist reads the album artist too", () => {
    expect(titles(smartTracks(rules([rule("artist", "is", "miles davis")]), lib))).toEqual(["So What"]);
    expect(titles(smartTracks(rules([rule("artist", "contains", "joni")]), lib))).toEqual(["Blue", "A Case of You"]);
  });
  test("album matches on the album tag", () => {
    expect(titles(smartTracks(rules([rule("album", "is", "blue")]), lib))).toEqual(["Blue", "A Case of You"]);
  });
  test("an empty value filters nothing out", () => {
    expect(smartTracks(rules([rule("artist", "contains", "  ")]), lib)).toHaveLength(4);
  });
});

describe("number rules", () => {
  test("year is, at least and at most", () => {
    expect(titles(smartTracks(rules([rule("year", "is", "1971")]), lib))).toEqual(["Blue", "A Case of You"]);
    expect(titles(smartTracks(rules([rule("year", "at least", "1970")]), lib))).toEqual(["Blue", "A Case of You"]);
    expect(titles(smartTracks(rules([rule("year", "at most", "1960")]), lib))).toEqual(["So What"]);
  });
  test("between is inclusive and takes its bounds either way round", () => {
    expect(titles(smartTracks(rules([rule("year", "between", "1959", "1971")]), lib))).toEqual([
      "Blue",
      "A Case of You",
      "So What",
    ]);
    expect(titles(smartTracks(rules([rule("year", "between", "1971", "1959")]), lib))).toEqual([
      "Blue",
      "A Case of You",
      "So What",
    ]);
    // one box filled reads as "at least"
    expect(titles(smartTracks(rules([rule("year", "between", "1961", "")]), lib))).toEqual([
      "Blue",
      "A Case of You",
    ]);
  });
  test("duration counts seconds", () => {
    expect(titles(smartTracks(rules([rule("duration", "at least", "300")]), lib))).toEqual(["So What"]);
    expect(titles(smartTracks(rules([rule("duration", "at most", "200")]), lib))).toEqual(["Blue"]);
  });
  test("a track missing the tag matches no number rule", () => {
    expect(titles(smartTracks(rules([rule("year", "at least", "0")]), lib))).not.toContain("Untagged");
    // secs 0 is unread
    expect(titles(smartTracks(rules([rule("duration", "at least", "0")]), lib))).not.toContain("Untagged");
  });
});

describe("added rules", () => {
  // a fixed now, and dates well clear of midnight, so the boxes read the same in every timezone
  const NOW = Date.UTC(2026, 0, 15, 12) / 1000;
  const daysAgo = (n: number) => Math.floor(NOW - n * 86_400);
  const dated = [
    t("Fresh", { added: daysAgo(1) }),
    t("LastMonth", { added: daysAgo(20) }),
    t("Old", { added: daysAgo(200) }),
    // added 0: a file the backend could not date
    t("Dateless"),
  ];
  const got = (rs: Rule[], more: Partial<SmartRules> = {}) => titles(smartTracks(rules(rs, more), dated, undefined, NOW));

  test("in the last counts days back from now", () => {
    expect(got([rule("added", "in the last", "30")])).toEqual(["Fresh", "LastMonth"]);
    expect(got([rule("added", "in the last", "365")])).toEqual(["Fresh", "LastMonth", "Old"]);
  });
  test("before and after compare against the day named", () => {
    expect(got([rule("added", "before", "2026-01-01")])).toEqual(["LastMonth", "Old"]);
    expect(got([rule("added", "after", "2026-01-01")])).toEqual(["Fresh"]);
  });
  test("an empty box filters nothing out, and an undated track matches no added rule", () => {
    expect(got([rule("added", "in the last", "")])).toEqual(["Fresh", "LastMonth", "Old"]);
    expect(got([rule("added", "before", "")])).toEqual(["Fresh", "LastMonth", "Old"]);
    expect(got([rule("added", "after", "2000-01-01")])).not.toContain("Dateless");
  });
  test("sort added is newest first, undated last", () => {
    expect(got([], { sort: "added" })).toEqual(["Fresh", "LastMonth", "Old", "Dateless"]);
    expect(got([], { sort: "added", limit: 2 })).toEqual(["Fresh", "LastMonth"]);
  });
});

describe("all, any and favorites", () => {
  test("all needs every rule and any needs one", () => {
    const rs = [rule("artist", "is", "joni mitchell"), rule("title", "contains", "you")];
    expect(titles(smartTracks(rules(rs), lib))).toEqual(["A Case of You"]);
    expect(titles(smartTracks({ match: "any", rules: rs }, lib))).toEqual(["Blue", "A Case of You"]);
  });
  test("favorite is the favorites playlist", () => {
    const fav = new Set(["Blue.mp3"]);
    expect(titles(smartTracks(rules([rule("favorite", "is")]), lib, fav))).toEqual(["Blue"]);
    expect(titles(smartTracks(rules([rule("favorite", "is not", "x")]), lib, fav))).not.toContain("Blue");
    // no favorites yet
    expect(smartTracks(rules([rule("favorite", "is")]), lib)).toHaveLength(0);
  });
  test("no rules keeps the whole library", () => {
    expect(smartTracks(rules([]), lib)).toHaveLength(4);
    expect(smartTracks(undefined, lib)).toHaveLength(4);
  });
});

describe("sort and limit", () => {
  test("sort orders by a column, untagged last", () => {
    expect(titles(smartTracks(rules([], { sort: "year" }), lib))[0]).toBe("So What");
    expect(titles(smartTracks(rules([], { sort: "year" }), lib))[3]).toBe("Untagged");
  });
  test("limit keeps the first tracks after sorting", () => {
    expect(titles(smartTracks(rules([], { sort: "duration", limit: 2 }), lib))).toEqual(["Blue", "A Case of You"]);
    expect(titles(smartTracks(rules([], { sort: "duration" }), lib))).toEqual(["Blue", "A Case of You", "So What", "Untagged"]);
    // a limit past the end keeps all
    expect(smartTracks(rules([], { limit: 9 }), lib)).toHaveLength(4);
  });
  test("the library array is not sorted in place", () => {
    const before = titles(lib);
    smartTracks(rules([], { sort: "title" }), lib);
    expect(titles(lib)).toEqual(before);
  });
});
