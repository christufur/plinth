// @ts-expect-error bun's built-in test module; run with `bun test src/lib` (no @types/bun installed)
import { describe, expect, test } from "bun:test";
import { lineAt, parseLrc } from "./lrc";

describe("parseLrc", () => {
  test("reads times and text, in order", () => {
    const got = parseLrc("[00:12.34]second\n[00:01.00]first");
    expect(got).toEqual([
      { time: 1, text: "first" },
      { time: 12.34, text: "second" },
    ]);
  });

  test("one line with several times appears at each of them", () => {
    const got = parseLrc("[00:10.00][01:10.50]chorus");
    expect(got).toEqual([
      { time: 10, text: "chorus" },
      { time: 70.5, text: "chorus" },
    ]);
  });

  test("takes milliseconds as well as hundredths, and minutes past ten", () => {
    expect(parseLrc("[10:05.123]late")[0].time).toBeCloseTo(605.123, 3);
    expect(parseLrc("[00:05.5]half")[0].time).toBeCloseTo(5.5, 3);
    expect(parseLrc("[00:05]whole")[0].time).toBe(5);
  });

  test("drops metadata, blank lines and stray text", () => {
    const sheet = "[ar:Band]\n[ti:Song]\n[offset:+200]\nplain words\n[00:01.00]\n\n[00:02.00]real line\n";
    expect(parseLrc(sheet)).toEqual([{ time: 2, text: "real line" }]);
  });

  test("an empty or unsynced sheet has no lines", () => {
    expect(parseLrc("")).toEqual([]);
    expect(parseLrc("just plain lyrics\nno times at all")).toEqual([]);
  });
});

describe("lineAt", () => {
  const lines = parseLrc("[00:01.00]a\n[00:05.00]b\n[00:09.50]c");

  test("finds the line playing now", () => {
    // before the first line
    expect(lineAt(lines, 0.5)).toBe(-1);
    expect(lineAt(lines, 1)).toBe(0);
    expect(lineAt(lines, 4.99)).toBe(0);
    expect(lineAt(lines, 5)).toBe(1);
    // the last line holds to the end
    expect(lineAt(lines, 100)).toBe(2);
    expect(lineAt([], 3)).toBe(-1);
  });
});
