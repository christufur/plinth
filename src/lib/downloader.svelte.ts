import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { play } from "$lib/player.svelte";
import { library, load, type Track } from "$lib/library.svelte";

// one download at a time, shared by the URL form in the header and the status rows in main
export const dl = $state({
  url: "",
  running: false,
  error: null as string | null,
  // 0..1; null = not started, 1 = converting
  pct: null as number | null,
  // where the last download landed
  saved: null as { name: string; path: string } | null,
});

// Parent folder of a path, for both / and \ separators.
function folderName(path: string): string {
  const parts = path.split(/[\\/]+/).filter(Boolean);
  return parts.length > 1 ? parts[parts.length - 2] : (parts[0] ?? path);
}

void listen<number>("download_progress", (e) => (dl.pct = Math.max(dl.pct ?? 0, e.payload)));

export async function download() {
  const link = dl.url.trim();
  if (!link || dl.running) return;
  dl.running = true;
  dl.error = null;
  dl.pct = null;
  dl.saved = null;
  try {
    const t = await invoke<Track>("download_audio", { url: link, dir: library.folder });
    // sorted position + fresh tags; cache keeps it cheap
    if (library.folder) await load(library.folder);
    // no folder: nothing to scan
    else library.tracks = [t, ...library.tracks.filter((x) => x.path !== t.path)];
    dl.saved = { name: folderName(t.path), path: t.path };
    dl.url = "";
    await play(t.path, library.tracks.map((x) => x.path));
  } catch (e) {
    // the Rust command returns Err(String)
    dl.error = String(e);
  } finally {
    dl.running = false;
  }
}
