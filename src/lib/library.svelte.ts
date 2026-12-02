import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import { cleanTitle } from "$lib/tags";

export type Track = {
  path: string;
  title: string;
  artist: string | null;
  album_artist: string | null;
  album: string | null;
  track_no: number | null;
  disc: number | null;
  year: number | null;
  secs: number;
  // unix seconds the file was added to disk; 0 = unknown
  added: number;
};

export const library = $state({
  tracks: [] as Track[],
  folder: null as string | null,
});

export async function load(dir: string) {
  const switched = library.folder !== dir;
  library.folder = dir;
  localStorage.setItem("folder", dir);
  // the tag cache lists the folder at once; the scan then adds or corrects whatever changed
  if (switched || !library.tracks.length) {
    const known = await invoke<Track[]>("cached_tracks", { path: dir });
    if (library.folder === dir) library.tracks = known;
  }
  const scanned = await invoke<Track[]>("scan_folder", { path: dir });
  if (library.folder === dir) library.tracks = scanned;
}
// Rust rescans when the folder changes on disk; the player works off paths, so swapping is enough.
// A scan of the folder the user just left can land after the switch, so only this folder's counts.
listen<{ root: string; tracks: Track[] }>("library_changed", (e) => {
  if (e.payload.root === library.folder) library.tracks = e.payload.tracks;
});
export async function pick() {
  const dir = await open({ directory: true });
  if (dir) load(dir);
}
// cover art for a track, cached per path so skipping back or reopening an album doesn't re-read the file
const covers = new Map<string, Promise<string | null>>();
// a download's tags are the video's own words; the cleaned pair is what a search matches, and what
// the Rust side files an album-less track's fetched art under
export const lookupNames = (t: Track | undefined) => {
  const c = cleanTitle(t?.title ?? "", t?.artist ?? null);
  return { artist: c.artist || null, title: c.title || null };
};
export const coverOf = (path: string) =>
  covers.get(path) ??
  covers
    .set(path, invoke<string | null>("cover_art", { path, ...lookupNames(library.tracks.find((t) => t.path === path)) }))
    .get(path)!;

// art that only the online look-up has, by path: reactive, so a view already showing the placeholder
// repaints the moment it lands
export const fetchedArt = $state({ byPath: {} as Record<string, string> });
export function setFetchedArt(path: string, url: string) {
  covers.set(path, Promise.resolve(url));
  fetchedArt.byPath[path] = url;
}

const saved = localStorage.getItem("folder");
if (saved) load(saved);

// album artist groups compilations; untagged fields get an explicit "Unknown"

export const artistOf = (t: Track) => t.album_artist ?? t.artist ?? "Unknown Artist";
// same album name by different artists must stay separate; no album tag = not in any album (yt downloads)
export const albumKey = (t: Track) => (t.album ? `${artistOf(t)}\0${t.album}` : null);

// [key, track count], sorted by key, returns [key, Track[]]
export const group = (tracks: Track[], key: (t: Track) => string | null) => {
  const m = new Map<string, Track[]>();
  for (const t of tracks) {
    const k = key(t);
    if (k !== null) (m.get(k) ?? m.set(k, []).get(k)!).push(t);
  }
  return [...m].sort((a, b) => a[0].localeCompare(b[0]));
};

export const matches = (tracks: Track[], query: string) => {
  return tracks.filter(t => t.title.toLowerCase().includes(query.toLowerCase()) || t.artist?.toLowerCase().includes(query.toLowerCase()) || t.album?.toLowerCase().includes(query.toLowerCase()));
};

//localecompare for text, numbers for year and time
export const sortBy = (tracks: Track[], key: (t: Track) => string | number | null, dir: "asc" | "desc" = "asc") => {
  const s = dir === "asc" ? 1 : -1;
  return [...tracks].sort((a, b) => {
    const x = key(a), y = key(b);
    if (x === y) return 0;
    // empty values last in both directions
    if (x === null) return 1;
    if (y === null) return -1;
    return s * (typeof x === "string" ? x.localeCompare(y as string) : x - (y as number));
  });
};
