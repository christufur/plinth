import { invoke } from "@tauri-apps/api/core";
import { library, setFetchedArt, albumKey, artistOf, lookupNames, type Track } from "$lib/library.svelte";

export type FetchedLyrics = { synced: string | null; plain: string | null };

// Online look-ups, cached in app data by Rust. Nothing here writes a file: that is the tag editor's
// explicit "Save into file". Every call degrades to null offline rather than raising.
//
// A cover is fetched once per album: one track brings it home and every track of the album then
// reads it from the same cache, so the whole album costs one request.

// The switch for those look-ups. Off means no request is made at all; what the cache already holds
// still shows, since that is local (the Rust `cover_art` fallback reads it without asking anyone).
export const online = $state({ enabled: localStorage.getItem("online") !== "off" });

export function toggleOnline() {
  online.enabled = !online.enabled;
  localStorage.setItem("online", online.enabled ? "on" : "off");
}

// A download's tags are the video's own words ("Song (Official Video)"), which no lyric sheet or
// MusicBrainz search matches; the cleaned pair goes along so Rust looks up what the song is called.
const asked = new Set<string>();
/** What a cover is filed under: the album's name, or the song when it has no album tag. */
const coverKey = (t: Track) => albumKey(t) ?? `recording\0${artistOf(t)}\0${lookupNames(t).title ?? t.title}`;

export function ensureCover(t: Track): Promise<string | null> {
  const key = coverKey(t);
  if (!online.enabled || asked.has(key)) return Promise.resolve(null);
  asked.add(key);
  return invoke<string | null>("fetch_cover", { path: t.path, ...lookupNames(t) })
    .then((url) => {
      if (!url) return null;
      // the album's other tracks read the cache themselves; marking them here saves those calls
      for (const x of library.tracks) {
        if (coverKey(x) === key) setFetchedArt(x.path, url);
      }
      return url;
    })
    .catch(() => {
      // offline, most likely: the next play can ask again
      asked.delete(key);
      return null;
    });
}

const pending = new Map<string, Promise<FetchedLyrics | null>>();

/**
 * Lyrics for a track; the same track asked twice (the panel reopened) shares the one request. With
 * look-ups off only the cache answers, so a closed switch never leaves a request in flight.
 */
export const lyricsOf = (path: string) => {
  // off answers from the cache alone, and only the tags key that
  if (!online.enabled) return invoke<FetchedLyrics | null>("cached_lyrics", { path }).catch(() => null);
  const t = library.tracks.find((x) => x.path === path);
  const p =
    pending.get(path) ?? invoke<FetchedLyrics | null>("fetch_lyrics", { path, ...lookupNames(t) }).catch(() => null);
  pending.set(path, p);
  return p;
};
