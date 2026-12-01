<script lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import Heart from "@lucide/svelte/icons/heart";
  import ImageIcon from "@lucide/svelte/icons/image";
  import ListMusic from "@lucide/svelte/icons/list-music";
  import PictureInPicture2 from "@lucide/svelte/icons/picture-in-picture-2";
  import { player, upcoming } from "$lib/player.svelte";
  import { library, coverOf, fetchedArt, type Track } from "$lib/library.svelte";
  import { ensureCover } from "$lib/online.svelte";
  import { isFavorite, toggleFavorite } from "$lib/playlists.svelte";
  import QueuePopover from "$lib/QueuePopover.svelte";
  import SeekBar from "$lib/SeekBar.svelte";
  import Transport from "$lib/Transport.svelte";
  import VolumeControl from "$lib/VolumeControl.svelte";

  let { onopen, onnowplaying }: { onopen: (t: Track, kind: "albums" | "artists") => void; onnowplaying: () => void } = $props();

  let current = $derived(library.tracks.find((t) => t.path === player.track));
  let title = $derived(current?.title ?? (player.track ? "—" : "Not playing"));
  let fav = $derived(isFavorite(player.track));

  let queueOpen = $state(false);
  let queueBox: HTMLElement;
  let queueBtn: HTMLButtonElement;
  function closeQueue() {
    queueOpen = false;
    queueBtn.focus();
  }

  // reactive variables for marquee animation
  let titleW = $state(0);
  let textW = $state(0);
  let overflow = $derived(textW > titleW);

  // cover for the playing track
  let cover = $state<string | null>(null);
  $effect(() => {
    const path = player.track;
    cover = null;
    if (!path) return;
    // a cover fetched online lands in fetchedArt later; this must not blank it when it does
    coverOf(path).then((c) => {
      if (player.track !== path) return;
      cover = c;
      // only a file and folder with nothing ask online, and only once that read has answered: the bar
      // is the one place every track passes through, so it asks the album for the Now Playing screen
      const t = library.tracks.find((x) => x.path === path);
      if (!c && t) ensureCover(t);
    });
  });
  let shown = $derived(cover ?? (player.track ? (fetchedArt.byPath[player.track] ?? null) : null));
</script>

<!-- click outside the queue panel closes it -->
<svelte:window onpointerdown={(e) => queueOpen && !queueBox.contains(e.target as Node) && (queueOpen = false)} />

<footer>
  <div class="now">
    <!-- same size with or without art, so the bar keeps its height while a cover loads -->
    <button
      class="cover"
      aria-label="Open Now Playing"
      data-tip="Now Playing"
      disabled={!player.track}
      onclick={onnowplaying}
    >
      {#if shown}<img src={shown} alt="" />{:else}<ImageIcon size={32} strokeWidth={1.25} />{/if}
    </button>
    <div class="meta">
      <button
        class="title"
        class:idle={!player.track}
        class:fade={overflow}
        title={current ? title : undefined}
        disabled={!current?.album}
        onclick={() => current && onopen(current, "albums")}
        bind:clientWidth={titleW}
      >
        <div class="marquee" class:scrolling={overflow}>
          <span bind:clientWidth={textW}>{title}</span>
          {#if overflow}
            <span aria-hidden="true">{title}</span>
          {/if}
        </div>
      </button>
      <!-- idle has no artist line, so "Not playing" centres on the cover -->
      {#if player.track}
        <button class="artist cell" disabled={!current} onclick={() => current && onopen(current, "artists")}>{current?.artist ?? "No artist"}</button>
      {/if}
    </div>
    <button
      class="icon"
      class:on={fav}
      aria-pressed={fav}
      aria-label="Favorite"
      data-tip={fav ? "Remove from favorites" : "Add to favorites"}
      disabled={!player.track}
      onclick={() => player.track && toggleFavorite(player.track)}><Heart size={20} fill={fav ? "currentColor" : "none"} /></button
    >
  </div>

  <div class="center">
    <SeekBar />
    <Transport />
  </div>

  <div class="side">
    <button class="icon" aria-label="Open mini player" data-tip="Mini player: small window that stays on top" onclick={() => invoke("open_popout")}
      ><PictureInPicture2 size={20} /></button
    >
    <div class="queue-box" bind:this={queueBox}>
      <button
        class="btn queue-btn"
        bind:this={queueBtn}
        aria-expanded={queueOpen}
        aria-label="Queue, {upcoming()} up next"
        data-tip="Queue: what plays next"
        data-tip-end
        onclick={() => (queueOpen = !queueOpen)}
        ><ListMusic size={18} /><span class="queue-word">Queue · </span>{upcoming()}</button
      >
      {#if queueOpen}<QueuePopover onclose={closeQueue} />{/if}
    </div>
    <VolumeControl />
  </div>
</footer>

<style>
  footer {
    position: fixed;
    bottom: 0;
    left: 0;
    right: 0;
    display: grid;
    /* the right side never shrinks below its controls, so it can't slide under the progress times */
    grid-template-columns: minmax(16rem, 1fr) minmax(12rem, 34rem) minmax(max-content, 1fr);
    gap: 16px;
    align-items: center;
    box-sizing: border-box;
    height: var(--bar-h);
    padding: 0 12px;
    background: var(--ground);
    border-top: 1px solid var(--rule);
  }
  .now {
    display: flex;
    align-items: center;
    gap: 14px;
    min-width: 0;
  }
  .cover {
    padding: 0;
    border: none;
    cursor: pointer;
    width: 80px;
    height: 80px;
    flex: none;
    display: grid;
    place-items: center;
    border-radius: 4px;
    /* no clipping here: the tip hangs outside the button, and the art rounds its own corners */
    background: var(--surface);
    color: var(--faint);
  }
  .cover:disabled {
    cursor: default;
  }
  .cover img {
    width: 100%;
    height: 100%;
    border-radius: 4px;
    object-fit: cover;
  }
  .meta {
    min-width: 0;
    max-width: 22rem;
  }
  .title {
    all: unset;
    display: block;
    box-sizing: border-box;
    width: 100%;
    cursor: pointer;
    overflow: hidden;
    white-space: nowrap;
    font-size: 17px;
    font-weight: 500;
  }
  .title:disabled {
    cursor: default;
  }
  /* nothing loaded: the placeholder sits back instead of shouting like a song title */
  .title.idle {
    color: var(--muted);
    font-weight: 500;
  }
  /* soft edge shows the title runs on; hovering holds it still to read */
  .title.fade {
    mask-image: linear-gradient(90deg, #000 88%, transparent);
  }
  .title:hover .marquee {
    animation-play-state: paused;
  }
  .artist {
    all: unset;
    display: block;
    box-sizing: border-box;
    max-width: 100%;
    cursor: pointer;
    margin-top: 4px;
    font-size: 14px;
    color: var(--muted);
  }
  .center {
    display: grid;
    gap: 10px;
  }
  .artist:hover:not(:disabled) {
    color: var(--text);
    text-decoration: underline;
  }
  .title:focus-visible,
  .artist:focus-visible {
    outline: 2px solid var(--accent);
  }
  .side {
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: 16px;
  }
  .queue-box {
    /* the queue panel opens above this */
    position: relative;
  }
  .queue-btn {
    height: 40px;
    padding: 0 16px;
    font-size: 14px;
  }
  .queue-btn[aria-expanded="true"] {
    background: var(--raised);
    border-color: var(--raised);
  }
  .marquee {
    display: inline-block;
    width: max-content;
  }
  .marquee.scrolling {
    animation: marquee 10s linear infinite;
  }
  /* inline spans report clientWidth 0, so the text width needs inline-block */
  .marquee span {
    display: inline-block;
  }
  /* gap between the two copies, same on both so -50% lands on the second copy;
     margin, not padding, because clientWidth leaves margin out of the overflow check */
  .marquee.scrolling span {
    margin-right: 3rem;
  }
  /* the default window is 1000px wide: the title gets the room before the fixed-width centre does.
     The centre's floor is 18rem, not 12rem, because that is the least the transport lays out in: shuffle,
     previous, play, next and repeat, plus the inline padding that lines those ends up with the seek bar. A
     floor under that let the column collapse and spilled the transport over both sides. The left gives up
     4rem here so a shrinking window reaches the narrow band without ever going under the three minimums. */
  @media (max-width: 1200px) {
    footer {
      /* the centre's max is a share, not 34rem: a fixed max grows to its limit before any fr column gets
         room, which left the title column at its 12rem floor and squeezed the title to a sliver */
      grid-template-columns: minmax(12rem, 1fr) minmax(18rem, 1fr) minmax(max-content, 1fr);
    }
  }
  /* narrow windows (the app's minimum is 720px). The three minimums plus spacing fit in the window:
       20 padding + 224 left + 16 gaps + 288 centre + ~146 side = 694 ≤ 720 (a three-digit queue count adds
     ~18 and still fits). The centre's 288 is the transport's own width, which is what keeps it from spilling;
     what is left over grows the title, which keeps ~112px for its text after the cover, gaps and heart. */
  @media (max-width: 900px) {
    footer {
      grid-template-columns: minmax(14rem, 1fr) minmax(18rem, 1fr) max-content;
      gap: 8px;
      padding: 0 10px;
    }
    .now {
      gap: 10px;
    }
    .side {
      gap: 6px;
    }
    .queue-btn {
      padding: 0 8px;
    }
    /* icon and count only: the word would eat the title's room, and the aria-label still names the button */
    .queue-word {
      display: none;
    }
    .cover {
      width: 56px;
      height: 56px;
    }
    .title {
      font-size: 15px;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .marquee.scrolling {
      animation: none;
    }
  }
  @keyframes marquee {
    from {
      transform: translateX(0);
    }
    to {
      transform: translateX(-50%);
    }
  }
</style>
