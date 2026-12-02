<script lang="ts">
  import { tick } from "svelte";
  import { ask } from "@tauri-apps/plugin-dialog";
  import MicVocal from "@lucide/svelte/icons/mic-vocal";
  import Disc3 from "@lucide/svelte/icons/disc-3";
  import Music from "@lucide/svelte/icons/music";
  import ListMusic from "@lucide/svelte/icons/list-music";
  import ListFilter from "@lucide/svelte/icons/list-filter";
  import Plus from "@lucide/svelte/icons/plus";
  import Search from "@lucide/svelte/icons/search";
  import Folder from "@lucide/svelte/icons/folder";
  import ArrowLeft from "@lucide/svelte/icons/arrow-left";
  import Sun from "@lucide/svelte/icons/sun";
  import Moon from "@lucide/svelte/icons/moon";
  import Globe from "@lucide/svelte/icons/globe";
  import GlobeLock from "@lucide/svelte/icons/globe-lock";
  import { player, play, toggle, seek, setVolume, next, prev, toggleMute, toggleShuffle, cycleRepeat, fmt } from "$lib/player.svelte";
  import { library, pick, artistOf, albumKey, group, matches, type Track } from "$lib/library.svelte";
  import { playlists, add, addSmart, setRules, rename, remove, moveTrack, favorites, type Playlist } from "$lib/playlists.svelte";
  import { smartTracks, type SmartRules } from "$lib/smart";
  import { syncPopout } from "$lib/popout.svelte";
  import { online, toggleOnline } from "$lib/online.svelte";
  import { trackMenu } from "$lib/menu";
  import { tagEditor } from "$lib/tagEdit.svelte";
  import Download from "$lib/Download.svelte";
  import DownloadStatus from "$lib/DownloadStatus.svelte";
  import PlayerBar from "$lib/PlayerBar.svelte";
  import NowPlaying from "$lib/NowPlaying.svelte";
  import TrackTable from "$lib/TrackTable.svelte";
  import TagEditor from "$lib/TagEditor.svelte";
  import SmartEditor from "$lib/SmartEditor.svelte";

  syncPopout();

  let nowPlaying = $state(false);
  let query = $state("");
  let searchEl = $state<HTMLInputElement>();

  // light/dark switch; until the user picks one, the system setting decides.
  // app.css colors use light-dark(), which follows color-scheme on the root element
  type Theme = "light" | "dark";
  let theme = $state<Theme>(
    (localStorage.getItem("theme") as Theme | null) ?? (matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light"),
  );
  $effect(() => {
    document.documentElement.style.colorScheme = theme;
  });
  function toggleTheme() {
    theme = theme === "dark" ? "light" : "dark";
    localStorage.setItem("theme", theme);
  }

  type View = "artists" | "albums" | "tracks" | "playlists";
  let view = $state<View>("tracks");
  let sel = $state<{ kind: "artists" | "albums" | "playlist"; v: string } | null>(null);
  let renaming = $state(false);

  let artists = $derived(group(library.tracks, artistOf));
  let albums = $derived(group(library.tracks, albumKey));
  let visible = $derived(
    query
      ? matches(library.tracks, query)
      : sel && sel.kind !== "playlist"
        ? library.tracks.filter((t) => (sel!.kind === "artists" ? artistOf(t) : albumKey(t)) === sel!.v)
        : library.tracks,
  );
  let nav = $derived([
    ["artists", "Artists", MicVocal, artists.length],
    ["albums", "Albums", Disc3, albums.length],
    ["tracks", "Tracks", Music, library.tracks.length],
    ["playlists", "Playlists", ListMusic, playlists.playlists.length],
  ] as const);

  let viewLabel = $derived(nav.find(([v]) => v === view)?.[1] ?? "Tracks");

  // playlists store paths; a file that left the library still shows, so row indexes stay right
  let byPath = $derived(new Map(library.tracks.map((t) => [t.path, t])));
  const missing = (path: string): Track => ({
    path,
    title: `${path.split(/[\\/]/).pop()} (missing)`,
    artist: null,
    album_artist: null,
    album: null,
    track_no: null,
    disc: null,
    year: null,
    secs: 0,
    added: 0,
  });
  // a smart playlist has no stored tracks: its rules run over the library each time it is shown
  const tracksOf = (p: Playlist) =>
    p.rules ? smartTracks(p.rules, library.tracks, favorites()) : p.tracks.map((path) => byPath.get(path) ?? missing(path));
  const totalSecs = (ts: Track[]) => ts.reduce((s, t) => s + t.secs, 0);
  // totals read as durations once they pass an hour: "30:55" for a short one, "2 h 10 min" for a library
  const long = (secs: number) => {
    if (secs < 3600) return fmt(secs);
    const h = Math.floor(secs / 3600);
    const m = Math.floor((secs % 3600) / 60);
    return m ? `${h} h ${m} min` : `${h} h`;
  };
  const albumCount = (ts: Track[]) => new Set(ts.map(albumKey).filter(Boolean)).size;
  const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? "" : "s"}`;
  let pl = $derived(sel?.kind === "playlist" ? playlists.playlists.find((p) => p.id === sel!.v) : undefined);
  let plTracks = $derived(pl ? tracksOf(pl) : []);
  let folderName = $derived(library.folder?.split(/[\\/]/).filter(Boolean).pop());

  // the open artist, album or playlist: its tracks
  let headTracks = $derived(pl ? plTracks : sel && !query ? visible : []);
  // a track list is on screen: TrackTable takes ↑/↓ there, so the player's plain-key volume steps stand down
  let listShown = $derived(!nowPlaying && !!library.folder && (!!pl || (!!sel && !query) || view === "tracks"));

  function go(v: View) {
    nowPlaying = false;
    view = v;
    sel = null;
    query = "";
  }
  function drill(kind: "artists" | "albums", v: string) {
    nowPlaying = false;
    sel = { kind, v };
    view = kind;
  }
  function openPlaylist(id: string, renameNow = false) {
    nowPlaying = false;
    sel = { kind: "playlist", v: id };
    view = "playlists";
    query = "";
    renaming = renameNow;
  }
  function newPlaylist() {
    const id = add();
    if (id) openPlaylist(id, true);
  }
  // null = closed; { id, name, rules } edits that playlist, {} is a new one
  let smartOpen = $state<{ id?: string; name?: string; rules?: SmartRules } | null>(null);
  function saveSmart(name: string, rules: SmartRules) {
    const editing = smartOpen?.id;
    smartOpen = null;
    if (editing) return setRules(editing, name, rules);
    const id = addSmart(name, rules);
    if (id) openPlaylist(id);
  }
  const playAll = (ts: Track[]) => ts.length && play(ts[0].path, ts.map((t) => t.path), 0);
  const menuFor = (t: Track) => trackMenu(t.path, { onnew: (id) => openPlaylist(id, true) });

  function commitRename(input: HTMLInputElement) {
    // Esc already cancelled; this is the blur from removing the input
    if (!renaming || !pl) return;
    renaming = false;
    const name = input.value.trim();
    if (name && name !== pl.name) rename(pl.id, name);
  }
  async function deletePlaylist() {
    if (!pl) return;
    const { id, name } = pl;
    const ok = await ask(`Delete "${name}"? The songs stay in your library.`, { title: "Delete playlist", kind: "warning" });
    if (!ok) return;
    remove(id);
    sel = null;
  }

  const keys: Record<string, () => void> = {
    " ": toggle,
    ArrowLeft: () => seek(player.pos - 5),
    ArrowRight: () => seek(player.pos + 5),
    n: () => next(),
    p: prev,
    m: toggleMute,
    s: toggleShuffle,
    r: cycleRepeat,
  };
  // volume steps: they keep plain ↑/↓ only where no track list is on screen, since the list takes those
  // keys there; Shift+↑/↓ is volume everywhere
  const volume: Record<string, () => void> = {
    ArrowUp: () => setVolume(Math.min(1, player.volume + 0.05)),
    ArrowDown: () => setVolume(Math.max(0, player.volume - 0.05)),
  };
  const playerKey = (e: KeyboardEvent) => {
    // a track list takes plain ↑/↓ wherever one is on screen, so the volume steps move to Shift there;
    // every other key keeps Shift as it always had it
    if (e.key === "ArrowUp" || e.key === "ArrowDown") return listShown && !e.shiftKey ? undefined : volume[e.key];
    return keys[e.key];
  };
  // ⌘/Ctrl+1..5 open the library views and Now Playing; the sidebar rows show their key on hover
  const views: Record<string, View | "now"> = { "1": "tracks", "2": "albums", "3": "artists", "4": "playlists", "5": "now" };
  const viewKey = (v: View) => `⌘${Object.keys(views).find((k) => views[k] === v)}`;
  const openFromPlayer = (t: Track, kind: "albums" | "artists") => {
    const key = kind === "albums" ? albumKey(t) : artistOf(t);
    if (!key) return;
    query = "";
    drill(kind, key);
  };

  function onkey(e: KeyboardEvent) {
    // an open dialog owns the keyboard
    if ((e.target as HTMLElement).closest("dialog")) return;
    if (e.key === "Escape") nowPlaying = false;
    if ((e.metaKey || e.ctrlKey) && e.key === "f") {
      e.preventDefault();
      nowPlaying = false;
      // Now Playing has no search box until it closes
      tick().then(() => searchEl?.focus());
      return;
    }
    // ⌘/Ctrl+1..5 open a view; still typing into a field means the number is text, not a shortcut
    const to = (e.metaKey || e.ctrlKey) && !e.altKey && !e.shiftKey ? views[e.key] : undefined;
    if (to && (e.target as HTMLElement).tagName !== "INPUT") {
      e.preventDefault();
      if (to === "now") nowPlaying = true;
      else go(to);
      return;
    }
    // leave ⌘M, ⌘R and the like to the system
    if (e.metaKey || e.ctrlKey || e.altKey || (e.target as HTMLElement).tagName === "INPUT") return;
    const fn = playerKey(e);
    if (fn) {
      e.preventDefault();
      fn();
    }
  }
</script>

<svelte:window onkeydown={onkey} />

<div class="app" class:full={nowPlaying}>
  {#if !nowPlaying}
  <header class="top">
    <label class="search">
      <Search size={16} aria-hidden="true" />
      <input
        type="search"
        placeholder="Search library"
        aria-label="Search the library (⌘F)"
        bind:this={searchEl}
        bind:value={query}
        oninput={() => {
          view = "tracks";
          sel = null;
        }}
        onkeydown={(e) => e.key === "Escape" && ((query = ""), searchEl?.blur())}
      />
      <kbd>⌘F</kbd>
    </label>
    <Download />
    <div class="top-actions">
      <button
        class="icon"
        onclick={toggleOnline}
        aria-pressed={online.enabled}
        aria-label="Online lookups"
        data-tip={online.enabled ? "Online lookups on" : "Online lookups off"}
        data-tip-below
        data-tip-end
      >
        {#if online.enabled}<Globe size={16} />{:else}<GlobeLock size={16} />{/if}
      </button>
      <button
        class="icon"
        onclick={toggleTheme}
        aria-label={theme === "dark" ? "Switch to light mode" : "Switch to dark mode"}
        data-tip="Switch theme"
        data-tip-below
        data-tip-end
      >
        {#if theme === "dark"}<Sun size={16} />{:else}<Moon size={16} />{/if}
      </button>
    </div>
  </header>
  {/if}

  <nav aria-label="Library">
    <div class="group first"><span>Browse by</span></div>
    {#each nav as [v, label, Icon, n]}
      <button
        class="nav lib"
        class:active={view === v && !pl && !nowPlaying}
        aria-current={view === v && !pl && !nowPlaying ? "page" : undefined}
        data-tip={`${label} (${viewKey(v)})`}
        data-tip-below
        onclick={() => go(v)}
      >
        <Icon size={16} />
        <span>{label}</span>
        <span class="num count">{n}</span>
      </button>
    {/each}
    <div class="group">
      <span>Your playlists</span>
      <button class="icon small" onclick={newPlaylist} aria-label="New playlist" data-tip="New playlist"><Plus size={16} /></button>
    </div>
    {#each playlists.playlists as p (p.id)}
      <button class="nav" class:active={pl?.id === p.id && !nowPlaying} aria-current={pl?.id === p.id && !nowPlaying ? "page" : undefined} onclick={() => openPlaylist(p.id)}>
        {#if p.rules}<ListFilter class="smart" size={14} aria-label="Smart playlist" />{/if}
        <span class="cell">{p.name}</span>
      </button>
    {:else}
      <p class="hint">No playlists yet. Click + to make one.</p>
    {/each}
    {#if playlists.error}
      <p class="error" role="alert">{playlists.error}</p>
    {/if}
    <button class="switcher" class:choose={!library.folder} onclick={pick} data-tip={library.folder ? `Change music folder (${library.folder})` : "Choose your music folder"}>
      <Folder size={16} />
      <span class="cell">{folderName ?? "Choose music folder"}</span>
    </button>
  </nav>

  <main>
    {#if nowPlaying}
      <NowPlaying onback={() => (nowPlaying = false)} onopen={openFromPlayer} />
    {:else}
    <DownloadStatus />

    {#if !library.folder}
      <div class="title-row">
        <div>
          <h1>{viewLabel}</h1>
          <p class="meta">No library yet</p>
        </div>
      </div>
      <div class="row head">
        <span class="num">#</span><span>Title</span><span>Artist</span><span>Album</span><span class="num">Year</span><span
          class="num">Time</span
        >
      </div>
      <section class="first-run">
        <ol class="steps">
          <li>
            <span class="step-num" aria-hidden="true">1</span>
            <span class="step-text">Choose your music folder</span>
            <button class="btn primary" onclick={pick}><Folder size={16} /> Open folder</button>
          </li>
          <li>
            <span class="step-num" aria-hidden="true">2</span>
            <span class="step-text">Browse by Tracks, Albums, or Artists in the sidebar</span>
          </li>
          <li>
            <span class="step-num" aria-hidden="true">3</span>
            <span class="step-text">Paste a YouTube URL at the top to add more songs</span>
          </li>
        </ol>
        <p class="reassure">Plinth reads that folder and never moves your files.</p>
      </section>
    {:else if pl || (sel && sel.kind !== "playlist" && !query)}
      {@const kind = pl ? "playlist" : sel!.kind}
      {@const id = pl?.id}
      {@const name = pl ? pl.name : kind === "albums" ? sel!.v.split("\0")[1] : sel!.v}
      {@const smart = !!pl?.rules}
      <button class="back" onclick={() => (pl ? go("playlists") : go(sel!.kind as View))}>
        <ArrowLeft size={14} />
        {pl ? "Playlists" : kind === "albums" ? "Albums" : "Artists"}
      </button>
      <section class="title-row">
        <div>
          {#if renaming && pl}
            <input
              class="rename"
              aria-label="Playlist name"
              value={pl.name}
              {@attach (el: HTMLInputElement) => {
                el.focus();
                el.select();
              }}
              onkeydown={(e) => {
                if (e.key === "Enter") commitRename(e.currentTarget);
                if (e.key === "Escape") renaming = false;
              }}
              onblur={(e) => commitRename(e.currentTarget)}
            />
          {:else}
            <h1 class="cell">{name}</h1>
          {/if}
          <p class="meta">
            {#if kind === "albums"}{sel!.v.split("\0")[0]} •{/if}
            {#if kind === "artists"}{plural(albumCount(headTracks), "album")} •{/if}
            {plural(headTracks.length, "track")} • {long(totalSecs(headTracks))}
          </p>
        </div>
        <div class="actions">
          <button class="btn primary" onclick={() => playAll(headTracks)} disabled={!headTracks.length}>Play</button>
          {#if pl}
            {#if smart}
              <button class="btn" onclick={() => (smartOpen = { id: pl.id, name: pl.name, rules: pl.rules })}>Edit rules</button>
            {:else}
              <button class="btn" onclick={() => (renaming = true)}>Rename</button>
            {/if}
            <button class="btn danger" onclick={deletePlaylist}>Delete</button>
          {/if}
        </div>
      </section>
      {#if pl && id}
        <TrackTable
          tracks={plTracks}
          empty={smart ? "No tracks match these rules yet." : "This playlist is empty. Right-click a track and choose Add to playlist."}
          onmenu={(t, i) => (smart ? trackMenu(t.path) : trackMenu(t.path, { from: { id, index: i }, onnew: (nid) => openPlaylist(nid, true) }))}
          onmove={smart ? undefined : (from, to) => moveTrack(id, from, to)}
          listKey="playlist:{id}"
        />
      {:else}
        <TrackTable tracks={visible} onmenu={menuFor} albumView={kind === "albums"} listKey="{kind}:{sel?.v}" />
      {/if}
    {:else if view === "tracks"}
      <div class="title-row">
        <div>
          <h1>{query ? "Search" : "Tracks"}</h1>
          <p class="meta">
            {query
              ? `${visible.length} of ${plural(library.tracks.length, "track")} match “${query}”`
              : `${plural(albums.length, "album")} • ${plural(library.tracks.length, "track")} • ${long(totalSecs(library.tracks))}`}
          </p>
        </div>
        <button class="btn primary" onclick={() => playAll(visible)} disabled={!visible.length}>Play</button>
      </div>
      <TrackTable
        tracks={visible}
        empty={query ? "No tracks match. Esc clears the search." : "No audio files found in this folder."}
        onmenu={menuFor}
        listKey="tracks"
      />
    {:else if view === "playlists"}
      <div class="title-row">
        <div>
          <h1>Playlists</h1>
          <p class="meta">
            {plural(playlists.playlists.length, "playlist")}{#if playlists.playlists.length}<span class="how">{" • "}Choose a playlist to see its songs</span>{/if}
          </p>
        </div>
        <div class="actions">
          <button class="btn" onclick={() => (smartOpen = {})}><ListFilter size={16} /> New smart playlist…</button>
          <button class="btn primary" onclick={newPlaylist}><Plus size={16} /> New playlist</button>
        </div>
      </div>
      <div class="row head" style:--cols="1fr 5rem 5rem">
        <span>Name</span><span class="num">Tracks</span><span class="num">Time</span>
      </div>
      {#each playlists.playlists as p (p.id)}
        {@const ts = tracksOf(p)}
        <button class="row" style:--cols="1fr 5rem 5rem" onclick={() => openPlaylist(p.id)}>
          <span class="cell id">{#if p.rules}<ListFilter class="smart" size={14} aria-hidden="true" />{/if}{p.name}</span>
          <span class="num">{ts.length}</span>
          <span class="num">{long(totalSecs(ts))}</span>
        </button>
      {:else}
        <p class="empty">No playlists yet. Make one with New playlist, or right-click a track.</p>
      {/each}
    {:else if view === "artists"}
      <div class="title-row">
        <div>
          <h1>Artists</h1>
          <p class="meta">
            {plural(artists.length, "artist")}{#if artists.length}<span class="how">{" • "}Choose an artist to see their songs</span>{/if}
          </p>
        </div>
      </div>
      <div class="row head" style:--cols="1fr 5rem 5rem">
        <span>Artist</span><span class="num">Albums</span><span class="num">Tracks</span>
      </div>
      {#each artists as [name, ts] (name)}
        <button class="row" style:--cols="1fr 5rem 5rem" onclick={() => drill("artists", name)}>
          <span class="cell id">{name}</span>
          <span class="num">{albumCount(ts)}</span>
          <span class="num">{ts.length}</span>
        </button>
      {:else}
        <p class="empty">No artists found. Songs need an artist tag to show here; the rest are under Tracks.</p>
      {/each}
    {:else}
      <div class="title-row">
        <div>
          <h1>Albums</h1>
          <p class="meta">
            {plural(albums.length, "album")}{#if albums.length}<span class="how">{" • "}Choose an album to see its songs</span>{/if}
          </p>
        </div>
      </div>
      <div class="row head" style:--cols="3fr 2fr 3.5rem 4rem 4rem">
        <span>Album</span><span>Artist</span><span class="num">Year</span><span class="num">Tracks</span><span class="num">Time</span>
      </div>
      {#each albums as [k, ts] (k)}
        <button class="row" style:--cols="3fr 2fr 3.5rem 4rem 4rem" onclick={() => drill("albums", k)}>
          <span class="cell id">{k.split("\0")[1]}</span>
          <span class="cell">{k.split("\0")[0]}</span>
          <span class="num">{ts.find((t) => t.year)?.year ?? "—"}</span>
          <span class="num">{ts.length}</span>
          <span class="num">{fmt(totalSecs(ts))}</span>
        </button>
      {:else}
        <p class="empty">No albums found. Tracks without an album tag only show under Tracks.</p>
      {/each}
    {/if}
    {/if}
  </main>
</div>

{#if !nowPlaying}
  <PlayerBar onopen={openFromPlayer} onnowplaying={() => (nowPlaying = true)} />
{/if}

<!-- right-click a track → Edit tags: the menu sets the track, this renders until Save or Cancel -->
{#if tagEditor.track}
  <TagEditor track={tagEditor.track} onclose={() => (tagEditor.track = null)} />
{/if}

<!-- a smart playlist's rules: new, or the open one's -->
{#if smartOpen}
  <SmartEditor name={smartOpen.name} rules={smartOpen.rules} onsave={saveSmart} onclose={() => (smartOpen = null)} />
{/if}

<style>
  /* sidebar runs the full height; the toolbar and list share the column beside it */
  .app {
    display: grid;
    grid-template-columns: var(--sidebar-w) minmax(0, 1fr);
    grid-template-rows: var(--top-h) minmax(0, 1fr);
    height: calc(100vh - var(--bar-h));
  }
  /* Now Playing has its own controls, so it takes the top bar's and player bar's room */
  .app.full {
    grid-template-rows: minmax(0, 1fr);
    height: 100vh;
    color-scheme: dark;
    /* inherited colour comes from body, which stays in the app's own scheme */
    color: var(--text);
  }
  nav {
    grid-row: 1 / -1;
    grid-column: 1;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 16px;
    padding: 0 var(--pad);
  }
  .search {
    display: flex;
    align-items: center;
    gap: 8px;
    width: min(100%, 22rem);
    /* gives way to the URL form before the header can overflow */
    min-width: 7rem;
    height: 36px;
    padding: 0 8px 0 14px;
    box-sizing: border-box;
    border-radius: 999px;
    background: var(--surface);
    color: var(--muted);
  }
  .search input {
    flex: 1;
    min-width: 0;
    border: none;
    outline: none;
    background: none;
    color: var(--text);
  }
  .search input::placeholder {
    color: var(--faint);
  }
  .search:focus-within {
    outline: 2px solid var(--accent);
    outline-offset: 2px;
  }
  kbd {
    padding: 1px 6px;
    border-radius: 4px;
    background: var(--raised);
    font: inherit;
    font-size: var(--fs-small);
    color: var(--muted);
  }
  /* narrow windows: search, URL form and theme button share one row, so each gives up room instead of clipping */
  @media (max-width: 900px) {
    .top {
      gap: 12px;
    }
    .search {
      width: 9.5rem;
      min-width: 0;
    }
    .top :global(form.yt) {
      min-width: 10rem;
    }
    kbd {
      display: none;
    }
  }
  .top-actions {
    display: flex;
    align-items: center;
    gap: 16px;
    margin-left: auto;
    height: 100%;
  }
  /* the library folder is the app's scope, so it stays pinned to the foot of the sidebar */
  .switcher {
    all: unset;
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: auto;
    padding: 12px 10px 4px;
    color: var(--muted);
    cursor: pointer;
  }
  .switcher:hover {
    color: var(--text);
  }
  .switcher:focus-visible {
    outline: 2px solid var(--accent);
  }
  /* before a folder is chosen this is the one thing to do, so it carries the accent */
  .switcher.choose {
    margin: 12px 0 0;
    padding: 8px 10px;
    border-radius: var(--radius-row);
    background: color-mix(in srgb, var(--accent) 14%, transparent);
    box-shadow: inset 0 0 0 1px var(--accent);
    color: var(--accent);
    font-weight: 600;
  }
  .switcher.choose:hover {
    color: var(--accent);
    background: color-mix(in srgb, var(--accent) 22%, transparent);
  }

  nav {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 12px 10px;
    overflow: auto;
    border-right: 1px solid var(--rule);
  }
  .nav {
    all: unset;
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 32px;
    padding: 0 10px;
    border-radius: var(--radius-row);
    color: var(--muted);
    cursor: pointer;
  }
  .nav:hover:not(.active) {
    background: var(--surface);
    color: var(--text);
  }
  /* library sections are plain rows too, with their count on the right */
  .count {
    margin-left: auto;
    color: var(--faint);
  }
  /* one step of tone, one weight, and the section's icon is the only blue */
  .nav.active {
    background: var(--raised);
    color: var(--text);
    font-weight: 600;
  }
  .lib.active :global(svg) {
    color: var(--accent);
  }
  .nav:focus-visible {
    outline: 2px solid var(--accent);
  }
  .group {
    display: flex;
    align-items: center;
    justify-content: space-between;
    margin: 24px 0 4px;
    padding: 0 0 0 10px;
    font-size: var(--fs-small);
    color: var(--faint);
  }
  /* the smart marker is a marker, not a button: it keeps the faint tone of a hint */
  :global(svg.smart) {
    flex: none;
    margin-right: 6px;
    vertical-align: -2px;
    color: var(--faint);
  }
  .group.first {
    margin-top: 0;
  }
  .icon.small {
    width: 28px;
    height: 28px;
  }
  .how {
    color: var(--faint);
  }
  .hint {
    margin: 4px 10px;
    font-size: var(--fs-small);
    color: var(--faint);
  }
  .error {
    margin: 8px 10px;
    color: var(--negative);
  }

  main {
    padding: 0 var(--pad) 40px;
    overflow: auto;
  }
  /* title, summary and Play sit on the page itself; the table below is set apart by space, not a band.
     the sides match the table row's own inset so the title and Play line up with the columns */
  .title-row {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 16px;
    min-height: 36px;
    margin: 12px 0 16px;
    padding: 0 20px 0 6px;
  }
  /* name, then a short summary on the same line; it drops under the name rather than clip */
  .title-row > div:first-child {
    display: flex;
    flex: 1;
    flex-wrap: wrap;
    align-items: baseline;
    column-gap: 16px;
    row-gap: 4px;
    min-width: 0;
  }
  h1 {
    /* a long playlist name ellipsizes instead of pushing Play out */
    min-width: 0;
    font-size: 24px;
    font-weight: 600;
    letter-spacing: -0.01em;
    line-height: 1.3;
  }
  .meta {
    margin: 0;
    flex: none;
    color: var(--muted);
  }
  .back {
    all: unset;
    display: inline-flex;
    align-items: center;
    gap: 6px;
    margin: 8px 0 0 6px;
    font-size: var(--fs-small);
    color: var(--muted);
    cursor: pointer;
  }
  .back:hover {
    color: var(--text);
  }
  .back:focus-visible {
    outline: 2px solid var(--accent);
  }
  .rename {
    width: 100%;
    max-width: 24rem;
    box-sizing: border-box;
    padding: 4px 10px;
    border: 1px solid var(--control);
    border-radius: 6px;
    background: var(--ground);
    font-size: 24px;
    font-weight: 600;
  }
  .actions {
    display: flex;
    gap: 8px;
  }
  /* first run: the table keeps its frame, and the steps sit where the tracks will appear */
  .first-run {
    margin-top: 8px;
    padding: 24px;
    border: 1px dashed var(--control);
    border-radius: var(--radius-row);
  }
  .steps {
    display: flex;
    flex-direction: column;
    gap: 16px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .steps li {
    display: flex;
    align-items: center;
    gap: 12px;
  }
  .steps .btn {
    margin-left: auto;
  }
  .step-num {
    display: grid;
    place-items: center;
    flex: none;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: var(--raised);
    font-size: var(--fs-small);
    color: var(--muted);
  }
  .step-text {
    color: var(--muted);
  }
  .reassure {
    /* lines up with the step text */
    margin: 16px 0 0 34px;
    font-size: var(--fs-small);
    color: var(--faint);
  }
</style>
