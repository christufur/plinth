<script lang="ts">
  import { untrack } from "svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { library, type Track } from "$lib/library.svelte";
  import { cleanTitle } from "$lib/tags";
  import Dialog from "$lib/Dialog.svelte";

  // rendered only while a track is set, so mounting is opening it
  let { track, onclose }: { track: Track; onclose: () => void } = $props();

  // the boxes keep text, so a cleared field is "remove"; the numbers are read on save.
  // untrack: a rescan after a save makes a new track object, and the open editor must not reset to it
  let title = $state(untrack(() => track.title));
  let artist = $state(untrack(() => track.artist ?? ""));
  let album = $state(untrack(() => track.album ?? ""));
  let albumArtist = $state(untrack(() => track.album_artist ?? ""));
  let year = $state(untrack(() => track.year?.toString() ?? ""));
  let trackNo = $state(untrack(() => track.track_no?.toString() ?? ""));
  let disc = $state(untrack(() => track.disc?.toString() ?? ""));
  let error = $state<string | null>(null);
  let saving = $state(false);
  const fields = () => JSON.stringify([title, artist, album, albumArtist, year, trackNo, disc]);
  const opened = fields();
  // what the online cache holds for this track; the "Save into file" button appears when it isn't empty
  let online = $state<{ art: boolean; lyrics: boolean } | null>(null);
  $effect(() => {
    invoke<{ art: boolean; lyrics: boolean }>("cached_online", { path: track.path })
      .then((c) => (online = c.art || c.lyrics ? c : null))
      .catch(() => (online = null));
  });

  async function saveOnline() {
    if (saving) return;
    saving = true;
    error = null;
    try {
      const updated = await invoke<Track>("save_online_tags", { path: track.path });
      library.tracks = library.tracks.map((t) => (t.path === updated.path ? updated : t));
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }

  // an unreadable number is no tag, which is also what an empty box means
  const num = (s: string) => {
    const n = Number.parseInt(s, 10);
    return Number.isFinite(n) && n >= 0 ? n : null;
  };

  function clean() {
    const done = cleanTitle(title, artist);
    title = done.title;
    artist = done.artist;
  }

  async function save() {
    if (saving) return;
    saving = true;
    error = null;
    try {
      const updated = await invoke<Track>("write_tags", {
        path: track.path,
        title,
        artist,
        album,
        albumArtist,
        year: num(year),
        trackNo: num(trackNo),
        disc: num(disc),
      });
      // in place, so the row updates now instead of on the watcher's rescan
      library.tracks = library.tracks.map((t) => (t.path === updated.path ? updated : t));
      onclose();
    } catch (e) {
      error = String(e);
    } finally {
      saving = false;
    }
  }
</script>

<Dialog label="tag-editor-title" changed={() => fields() !== opened} {onclose}>
    <form
      onsubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <h2 id="tag-editor-title">Edit tags</h2>
      <!-- "Song (Official Video)" is a download's title, so the file says which track this is -->
      <p class="file cell">{track.path.split(/[\\/]/).pop()}</p>

      <label>
        <span>Title</span>
        <input bind:value={title} {@attach (el: HTMLInputElement) => el.focus()} />
      </label>
      <label>
        <span>Artist</span>
        <input bind:value={artist} />
      </label>
      <label>
        <span>Album</span>
        <input bind:value={album} />
      </label>
      <label>
        <span>Album artist</span>
        <input bind:value={albumArtist} />
      </label>
      <div class="nums">
        <label>
          <span>Year</span>
          <input inputmode="numeric" maxlength="4" bind:value={year} />
        </label>
        <label>
          <span>Track #</span>
          <input inputmode="numeric" maxlength="3" bind:value={trackNo} />
        </label>
        <label>
          <span>Disc</span>
          <input inputmode="numeric" maxlength="3" bind:value={disc} />
        </label>
      </div>

      {#if error}<p class="error" role="alert">{error}</p>{/if}

      <!-- only what was fetched online, and only on this click: nothing else ever writes a file -->
      {#if online}
        <div class="online">
          <button type="button" class="btn" onclick={saveOnline} disabled={saving}>
            Save into file
          </button>
          <span class="what">
            {[online.art && "cover", online.lyrics && "lyrics"].filter(Boolean).join(" and ")}
          </span>
        </div>
      {/if}

      <div class="actions">
        <!-- only fills the boxes: the user still presses Save -->
        <button type="button" class="btn" onclick={clean} disabled={saving}>Clean up title</button>
        <button type="button" class="btn cancel" onclick={onclose} disabled={saving}>Cancel</button>
        <button type="submit" class="btn primary" disabled={saving}>Save</button>
      </div>
    </form>
</Dialog>

<style>
  form {
    display: flex;
    flex-direction: column;
    gap: 12px;
    /* the pinned action row pads the foot */
    padding: 20px 20px 0;
  }
  h2 {
    font-size: 16px;
  }
  .file {
    margin: -8px 0 0;
    font-size: var(--fs-small);
    color: var(--faint);
  }
  label {
    display: flex;
    flex-direction: column;
    gap: 4px;
    font-size: var(--fs-small);
    color: var(--muted);
  }
  input {
    /* an input's default width would push the narrow number boxes out of the dialog */
    min-width: 0;
    height: 32px;
    padding: 0 10px;
    box-sizing: border-box;
    border: 1px solid var(--control);
    border-radius: 6px;
    background: var(--ground);
    color: var(--text);
  }
  input:focus-visible {
    border-color: var(--accent);
    outline: none;
  }
  /* a year and two small numbers share the row; text boxes, not number ones, so no spin buttons */
  .nums {
    display: grid;
    grid-template-columns: minmax(0, 1.4fr) minmax(0, 1fr) minmax(0, 1fr);
    gap: 12px;
  }
  .error {
    margin: 0;
    color: var(--negative);
    font-size: var(--fs-small);
  }
  /* wraps in a narrow window like the actions row, so the label can't push the dialog wide */
  .online {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }
  .online .btn {
    height: 32px;
    padding: 0 14px;
  }
  .what {
    min-width: 0;
    color: var(--faint);
    font-size: var(--fs-small);
  }
  /* wraps in a narrow window; the auto margin keeps Cancel and Save at the right on either line */
  .actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-top: 4px;
  }
  .cancel {
    margin-left: auto;
  }
  .actions .btn {
    height: 32px;
    padding: 0 14px;
  }
</style>
