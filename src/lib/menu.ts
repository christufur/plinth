import { Menu } from "@tauri-apps/api/menu";
import { playlists, add, addTracks, removeTrack } from "$lib/playlists.svelte";
import { playNext, addToQueue } from "$lib/player.svelte";
import { editTags } from "$lib/tagEdit.svelte";

type Opts = {
  // set when the row is inside a plain playlist
  from?: { id: string; index: number };
  // open the playlist "+ New playlist…" just made
  onnew?: (id: string) => void;
};

// smart playlists fill themselves from their rules, so a track can neither be added to one nor removed from it
const addsTracks = (p: { rules?: unknown }) => !p.rules;

// native menu: keyboard and screen-reader support come with it
export async function trackMenu(path: string, { from, onnew }: Opts = {}) {
  const targets = playlists.playlists.filter(addsTracks);
  const menu = await Menu.new({
    items: [
      { text: "Play next", action: () => playNext([path]) },
      { text: "Add to queue", action: () => addToQueue([path]) },
      { item: "Separator" },
      {
        text: "Add to playlist",
        items: [
          ...targets.map((p) => ({ text: p.name, action: () => addTracks(p.id, [path]) })),
          ...(targets.length ? [{ item: "Separator" as const }] : []),
          {
            text: "+ New playlist…",
            action: () => {
              const id = add();
              if (!id) return;
              addTracks(id, [path]);
              onnew?.(id);
            },
          },
        ],
      },
      ...(from ? [{ text: "Remove from playlist", action: () => removeTrack(from.id, from.index) }] : []),
      { item: "Separator" },
      { text: "Edit tags…", action: () => editTags(path) },
    ],
  });
  await menu.popup();
}
