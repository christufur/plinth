<script lang="ts">
  import { dl, download } from "$lib/downloader.svelte";
</script>

<!-- YouTube red marks this as the download box, not the library search beside it -->
<form
  class="yt"
  onsubmit={(e) => {
    e.preventDefault();
    download();
  }}
>
  <!-- the YouTube play-button mark names the box; the input's aria-label says it in words -->
  <label class="yt-label" for="yt-url">
    <svg width="22" height="16" viewBox="0 0 22 16" aria-hidden="true"
      ><rect width="22" height="16" rx="4.5" fill="currentColor" /><path d="M9 4.5v7l6-3.5z" fill="#fff" /></svg
    >
  </label>
  <input
    id="yt-url"
    type="url"
    placeholder="Paste a video link"
    aria-label="YouTube URL to strip audio from"
    bind:value={dl.url}
    disabled={dl.running}
  />
  <button type="submit" aria-label="Strip audio" disabled={dl.running || !dl.url.trim()}>Strip<span class="wide">&nbsp;audio</span></button>
</form>

<style>
  .yt {
    display: flex;
    align-items: center;
    /* takes whatever the header has left over the search pill */
    flex: 1 1 auto;
    gap: 8px;
    min-width: 16rem;
    height: 36px;
    box-sizing: border-box;
    padding: 0 4px 0 14px;
    border: 1px solid var(--yt);
    border-radius: 999px;
    background: color-mix(in srgb, var(--yt) 7%, var(--ground));
  }
  .yt:focus-within {
    outline: 2px solid var(--yt);
    outline-offset: 1px;
  }
  .yt :global(svg) {
    flex: none;
    color: var(--yt);
  }
  /* names the box, so a pasted link is plainly a YouTube download and not a library search */
  .yt-label {
    display: flex;
    flex: none;
    color: var(--yt);
  }
  .yt input {
    flex: 1;
    min-width: 0;
    border: none;
    outline: none;
    background: none;
    color: var(--text);
  }
  .yt input::placeholder {
    color: var(--muted);
  }
  .yt button {
    flex: none;
    height: 28px;
    padding: 0 12px;
    border: none;
    border-radius: 999px;
    /* the action stays the app's own filled button; the red only names the box */
    background: var(--primary);
    color: var(--on-primary);
    font-weight: 600;
    cursor: pointer;
  }
  .yt button:focus-visible {
    outline: 2px solid var(--text);
    outline-offset: 2px;
  }
  /* narrow windows: the verb alone leaves the link room to show */
  @media (max-width: 900px) {
    .wide {
      display: none;
    }
  }
  .yt button:disabled {
    opacity: 0.4;
    cursor: default;
  }
</style>
