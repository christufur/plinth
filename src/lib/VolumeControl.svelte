<script lang="ts">
  import Volume2 from "@lucide/svelte/icons/volume-2";
  import Volume1 from "@lucide/svelte/icons/volume-1";
  import VolumeX from "@lucide/svelte/icons/volume-x";
  import { player, setVolume, toggleMute } from "$lib/player.svelte";
</script>

<div class="vol">
  <button class="icon" aria-label={player.volume ? "Mute" : "Unmute"} data-tip={player.volume ? "Mute (M)" : "Unmute (M)"} onclick={toggleMute}>
    {#if !player.volume}<VolumeX size={20} />{:else if player.volume < 0.5}<Volume1 size={20} />{:else}<Volume2 size={20} />{/if}
  </button>
  <!-- a range input draws no pseudo-elements, so the tip hangs on this wrapper and shows while the slider is hovered or focused -->
  <span class="slider" data-tip="Volume (Shift+↑/↓)" data-tip-end>
    <input
      type="range"
      aria-label="Volume"
      min="0"
      max="1"
      step="0.01"
      value={player.volume}
      oninput={(e) => setVolume(+e.currentTarget.value)}
    />
  </span>
</div>

<style>
  .vol {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--muted);
  }
  .slider {
    display: flex;
  }
  .vol input {
    width: clamp(4rem, 9vw, 9rem);
    /* volume is a setting, not data: no blue */
    accent-color: var(--muted);
  }
  /* narrow windows, in the player bar only: the slider is the first thing the bar can spare;
     mute and the ↑/↓ keys still work, and Now Playing keeps its own */
  @media (max-width: 900px) {
    :global(footer) .slider {
      display: none;
    }
  }
</style>
