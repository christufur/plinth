// @ts-expect-error bun's built-in test module; run with `bun test src/lib` (no @types/bun installed)
import { expect, test } from "bun:test";
import { cleanTitle } from "./tags";

const t = (title: string, artist: string | null = null) => cleanTitle(title, artist);

test("strips the download noise in brackets", () => {
  expect(t("Hotline Bling (Official Video)").title).toBe("Hotline Bling");
  expect(t("Hotline Bling (Official Music Video)").title).toBe("Hotline Bling");
  expect(t("Hotline Bling [Official Audio]").title).toBe("Hotline Bling");
  expect(t("Hotline Bling (Lyrics)").title).toBe("Hotline Bling");
  expect(t("Hotline Bling [Lyric Video]").title).toBe("Hotline Bling");
  expect(t("Hotline Bling (Visualizer)").title).toBe("Hotline Bling");
  expect(t("Hotline Bling (Audio)").title).toBe("Hotline Bling");
  expect(t("Hotline Bling (Official Video) [4K]").title).toBe("Hotline Bling");
  expect(t("Hotline Bling [HD]").title).toBe("Hotline Bling");
});

test("case does not matter, and noise can sit anywhere", () => {
  expect(t("hotline bling (OFFICIAL VIDEO)").title).toBe("hotline bling");
  expect(t("[Official Audio] Hotline Bling").title).toBe("Hotline Bling");
  expect(t("Hotline (Official Video) Bling").title).toBe("Hotline Bling");
});

test("noise left behind separators are trimmed", () => {
  expect(t("Hotline Bling - (Official Video)").title).toBe("Hotline Bling");
  expect(t("Hotline Bling | [Official Audio]").title).toBe("Hotline Bling");
  expect(t("Hotline Bling (Official Video) ").title).toBe("Hotline Bling");
  expect(t("Hotline Bling  [Official Audio]  (HD)").title).toBe("Hotline Bling");
});

test("feat., remix and live are part of the song", () => {
  expect(t("One Dance (feat. Wizkid & Kyla) (Official Video)").title).toBe("One Dance (feat. Wizkid & Kyla)");
  expect(t("One Dance (Remix) [Official Audio]").title).toBe("One Dance (Remix)");
  expect(t("One Dance (Live) (Official Video)").title).toBe("One Dance (Live)");
  // an unknown word keeps the group
  expect(t("One Dance (Acoustic)").title).toBe("One Dance (Acoustic)");
});

test("an artist-less \"Artist - Title\" splits, with any of the three dashes", () => {
  expect(t("Drake - Hotline Bling (Official Video)")).toEqual({ title: "Hotline Bling", artist: "Drake" });
  expect(t("Drake – Hotline Bling [Official Audio]")).toEqual({ title: "Hotline Bling", artist: "Drake" });
  expect(t("Drake — Hotline Bling")).toEqual({ title: "Hotline Bling", artist: "Drake" });
  // a title with hyphens but no spaced dash stays whole
  expect(t("Self Control")).toEqual({ title: "Self Control", artist: "" });
  // an existing artist wins: the title is not split
  expect(t("Drake - Hotline Bling", "Drake")).toEqual({ title: "Drake - Hotline Bling", artist: "Drake" });
});

test("leaves titles that are already clean alone", () => {
  expect(t("Hotline Bling", "Drake")).toEqual({ title: "Hotline Bling", artist: "Drake" });
  expect(cleanTitle("Hotline Bling", null)).toEqual({ title: "Hotline Bling", artist: "" });
});

test("a title that is all noise stays as it was", () => {
  expect(t("(Official Video)")).toEqual({ title: "(Official Video)", artist: "" });
});
