<script module lang="ts">
  import { SvelteMap } from "svelte/reactivity";
  // the selected row of each list, kept across view changes; the path finds it again after a re-sort or rescan
  const picked = new SvelteMap<string, { i: number; path: string }>();
</script>

<script lang="ts">
  import { onMount, tick } from "svelte";
  import { player, play, fmt } from "$lib/player.svelte";
  import { artistOf, sortBy, type Track } from "$lib/library.svelte";
  import { reorder } from "$lib/reorder";
  import { stepSel, type StepKey } from "$lib/selection";
  import AudioLines from "@lucide/svelte/icons/audio-lines";
  import GripVertical from "@lucide/svelte/icons/grip-vertical";
  import ArrowUp from "@lucide/svelte/icons/arrow-up";
  import ArrowDown from "@lucide/svelte/icons/arrow-down";

  let {
    tracks,
    empty = "No tracks.",
    onmenu,
    onmove,
    albumView = false,
    listKey,
  }: {
    tracks: Track[];
    // which list this is, so each keeps its own selected row
    listKey: string;
    empty?: string;
    onmenu?: (t: Track, index: number) => void;
    // set = playlist: ≡ handles, row numbers
    onmove?: (from: number, to: number) => void;
    // set = single album: tag track numbers, no artist/album columns (both are in the title)
    albumView?: boolean;
  } = $props();

  // each column carries its own label, sort key and cell text, so dropping one leaves the header and
  // the rows in step: they both walk this same array
  type Column = {
    label: string;
    sort: (t: Track) => string | number | null;
    text: (t: Track) => string | number;
    num?: boolean;
    // the title column keeps the full ink
    id?: boolean;
    // kept in the single-album view, where artist and album would only repeat the title
    inAlbum?: boolean;
  };
  const allColumns: Column[] = [
    { label: "Title", sort: (t) => t.title, text: (t) => t.title, id: true, inAlbum: true },
    { label: "Artist", sort: (t) => t.artist ?? artistOf(t), text: (t) => t.artist ?? artistOf(t) },
    { label: "Album", sort: (t) => t.album, text: (t) => t.album ?? "—" },
    { label: "Year", sort: (t) => t.year, text: (t) => t.year ?? "—", num: true, inAlbum: true },
    { label: "Time", sort: (t) => t.secs || null, text: (t) => (t.secs ? fmt(t.secs) : "—"), num: true, inAlbum: true },
  ];
  const columns = $derived(albumView ? allColumns.filter((c) => c.inAlbum) : allColumns);
  // set on the .row elements themselves: an inline custom property outranks the narrow-window
  // override that src/app.css puts on .row, so the album grid holds at every width
  const albumCols = "2.5rem 1fr 5rem 5rem";
  let sort = $state<{ col: string; dir: "asc" | "desc" } | null>(null);
  // first click ascending, second descending, third back to the list's own order.
  // keyed by label, not index: the album view drops columns, so an index would point at a different
  // column after a drill-in changes the list
  function sortOn(col: string) {
    if (sort?.col !== col) sort = { col, dir: "asc" };
    else sort = sort.dir === "asc" ? { col, dir: "desc" } : null;
  }
  // a playlist's order is its drag order, so it never sorts
  let sortCol = $derived(columns.find((c) => c.label === sort?.col));
  let shown = $derived(sortCol && !onmove ? sortBy(tracks, sortCol.sort, sort!.dir) : tracks);
  let paths = $derived(shown.map((t) => t.path));
  // a right-click (or ctrl-click) can also fire a click, which played the song;
  // skip clicks until the next real pointer press or key press
  let menued = false;

  // the row the keyboard and the pointer last picked; -1 until one is picked or once its track is gone.
  // index first: a playlist can hold the same path twice
  let saved = $derived(picked.get(listKey));
  let selIdx = $derived(!saved ? -1 : shown[saved.i]?.path === saved.path ? saved.i : shown.findIndex((t) => t.path === saved.path));
  const pick = (i: number) => picked.set(listKey, { i, path: shown[i].path });
  let rows = $state<HTMLElement>();

  // only the rows near the screen are in the page: 50k rows of buttons would freeze every keystroke.
  // Rows are one fixed height, so the scroll offset of the page's scroller says which ones those are
  // shorter lists render whole, so drag and focus stay plain
  const WINDOW = 200;
  // rows kept above and below the screen, so a fast scroll never shows a gap
  const EXTRA = 30;
  let scroller: HTMLElement | null = null;
  let view = $state({ top: 0, height: 1000, offset: 0, row: 28 });
  function measure() {
    if (!rows || !scroller) return;
    const box = scroller.getBoundingClientRect();
    view = {
      top: scroller.scrollTop,
      height: scroller.clientHeight,
      // the title above the table
      offset: rows.getBoundingClientRect().top - box.top + scroller.scrollTop,
      row: rows.querySelector<HTMLElement>("[data-item]")?.offsetHeight || 28,
    };
  }
  const big = $derived(shown.length > WINDOW);
  const first = $derived(big ? Math.min(shown.length, Math.max(0, Math.floor((view.top - view.offset) / view.row) - EXTRA)) : 0);
  const last = $derived(big ? Math.min(shown.length, Math.ceil((view.top - view.offset + view.height) / view.row) + EXTRA) : shown.length);
  const rowAt = (i: number) => rows?.querySelector<HTMLElement>(`[data-item="${i}"]`);
  // bring row i into the page and into view; it may be far off screen, so not yet rendered
  async function reveal(i: number, focus = false) {
    if (i < 0) return;
    await tick();
    if (!rowAt(i) && scroller) {
      scroller.scrollTop = view.offset + i * view.row - view.height / 2;
      measure();
      await tick();
    }
    const row = rowAt(i);
    row?.scrollIntoView({ block: "nearest" });
    if (focus) row?.querySelector<HTMLElement>("button.row")?.focus({ preventScroll: true });
  }
  onMount(() => {
    scroller = rows?.closest("main") ?? null;
    measure();
    scroller?.addEventListener("scroll", measure, { passive: true });
    const resized = new ResizeObserver(measure);
    if (scroller) resized.observe(scroller);
    // coming back to a list: bring its selected row into view
    reveal(selIdx);
    return () => {
      scroller?.removeEventListener("scroll", measure);
      resized.disconnect();
    };
  });

  const steps: Record<string, StepKey> = { ArrowUp: "up", ArrowDown: "down", Home: "home", End: "end" };
  function step(key: StepKey) {
    const at = stepSel(selIdx, shown.length, key);
    if (at === selIdx) return;
    pick(at);
    // when the keyboard is already in the table, focus follows the selection so Enter and the ring stay on it
    reveal(at, !!rows?.contains(document.activeElement));
  }
  // window-level like the player's own keys: ←/→ seek and Shift+↑/↓ set volume, so plain ↑/↓ walk the list
  function onkey(e: KeyboardEvent) {
    const el = e.target as HTMLElement;
    // ⌘F, Shift+↑/↓ volume, Alt+↑/↓ reorder
    if (e.metaKey || e.ctrlKey || e.altKey || e.shiftKey) return;
    // typing a search or a playlist name
    if (el.tagName === "INPUT" || el.isContentEditable) return;
    // an open dialog owns the keyboard
    if (el.closest("dialog")) return;
    const key = steps[e.key];
    if (key) {
      e.preventDefault();
      step(key);
    } else if (e.key === "Enter" && shown[selIdx] && (el === document.body || (!!rows?.contains(el) && el.tagName !== "BUTTON"))) {
      // Enter plays the selected row when no control holds the focus (the usual case) or only the list
      // itself does; a focused row or sort header keeps its own Enter, as does any button elsewhere
      e.preventDefault();
      play(shown[selIdx].path, paths, selIdx);
    }
  }
</script>

<svelte:window onkeydown={onkey} />

<div class="row head" class:handles={onmove} style:--cols={albumView ? albumCols : null}>
  <span class="num">#</span>
  {#each columns as col}
    {#if onmove}
      <span class:num={col.num}>{col.label}</span>
    {:else}
      <span class:num={col.num} role="columnheader" aria-sort={sort?.col === col.label ? (sort.dir === "asc" ? "ascending" : "descending") : "none"}>
        <button class="sort" class:num={col.num} onclick={() => sortOn(col.label)}>
          {col.label}
          {#if sort?.col === col.label}{#if sort.dir === "asc"}<ArrowUp size={12} />{:else}<ArrowDown size={12} />{/if}{/if}
        </button>
      </span>
    {/if}
  {/each}
</div>
<!-- keyed by index: a playlist can hold the same path twice -->
<div
  class="items"
  role="listbox"
  aria-label="Tracks"
  bind:this={rows}
  style:padding-top="{first * view.row}px"
  style:padding-bottom="{(shown.length - last) * view.row}px"
>
{#each shown.slice(first, last) as t, j (onmove ? first + j : t.path)}
  {@const i = first + j}
  <div class="item" role="presentation" data-item={i}>
    {#if onmove}
      <button class="handle" aria-label="Move {t.title} (Alt+Up/Down)" use:reorder={{ index: i, count: tracks.length, onmove }}
        ><GripVertical size={16} /></button
      >
    {/if}
    <button
      class="row"
      class:active={t.path === player.track}
      class:sel={i === selIdx}
      role="option"
      aria-selected={i === selIdx}
      style:--cols={albumView ? albumCols : null}
      onpointerdown={(e) => (menued = e.button !== 0 || e.ctrlKey)}
      onkeydown={() => (menued = false)}
      onclick={() => {
        if (menued) return;
        pick(i);
        play(t.path, paths, i);
      }}
      oncontextmenu={(e) => {
        menued = true;
        pick(i);
        if (!onmenu) return;
        e.preventDefault();
        onmenu(t, i);
      }}
    >
      <span class="num">
        {#if player.state === "playing" && t.path === player.track}<AudioLines size={14} aria-label="Playing" />{:else}{albumView
            ? (t.track_no ?? i + 1)
            : i + 1}{/if}
      </span>
      {#each columns as col}
        <span class:cell={!col.num} class:num={col.num} class:id={col.id}>{col.text(t)}</span>
      {/each}
    </button>
  </div>
{/each}
{#if !shown.length}
  <p class="empty">{empty}</p>
{/if}
</div>

<style>
  .sort {
    all: unset;
    position: relative;
    display: inline-flex;
    align-items: center;
    gap: 4px;
    cursor: pointer;
  }
  /* the arrow hangs right of every label, so no label moves when a column is sorted */
  .sort :global(svg) {
    position: absolute;
    left: calc(100% + 2px);
  }
  .sort:hover {
    color: var(--text);
  }
  .sort:focus-visible {
    outline: 2px solid var(--accent);
  }
  /* the keyboard's row: a lifted plate, so it reads apart from the hover tint */
  .items .row.sel,
  .items .row.sel:hover {
    background: var(--raised);
    box-shadow: inset 0 0 0 1px var(--control);
  }
  /* selected and playing at once: the blue tint sits on the lifted plate */
  .items .row.sel.active {
    background: color-mix(in srgb, var(--accent) 14%, var(--raised));
  }
  .item {
    display: flex;
  }
  .handle {
    all: unset;
    flex: none;
    display: grid;
    place-items: center;
    width: 1.5rem;
    color: var(--faint);
    cursor: grab;
    /* keep pointer drags from scrolling the list */
    touch-action: none;
    user-select: none;
  }
  .handles {
    padding-left: calc(1.5rem + 12px);
  }
</style>
