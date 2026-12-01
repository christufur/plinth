<script lang="ts">
  import type { Snippet } from "svelte";

  // a native modal: the page behind goes inert (no Tab out, no shortcuts), Escape cancels, and focus
  // returns to where it was. Rendered only while open, so mounting is opening it.
  let {
    label,
    width = "28rem",
    changed = () => false,
    onclose,
    children,
  }: {
    // id of the heading that names the dialog
    label: string;
    width?: string;
    // edits made: then a click outside must not throw them away
    changed?: () => boolean;
    onclose: () => void;
    children: Snippet;
  } = $props();

  const back = document.activeElement as HTMLElement | null;
</script>

<dialog
  aria-labelledby={label}
  style:width="min({width}, calc(100vw - 32px))"
  {@attach (el: HTMLDialogElement) => {
    el.showModal();
    return () => back?.focus();
  }}
  oncancel={(e) => {
    // closing is the parent's call: it unmounts this
    e.preventDefault();
    onclose();
  }}
  onclick={(e) => e.target === e.currentTarget && !changed() && onclose()}
>
  {@render children()}
</dialog>

<style>
  dialog {
    /* a step above the page, as the queue panel is */
    --dialog-bg: light-dark(#fff, #242424);
    box-sizing: border-box;
    max-height: calc(100vh - 32px);
    /* the content pads itself, so a click on the dialog element itself is a click outside */
    padding: 0;
    border: none;
    border-radius: 16px;
    /* a short window scrolls the dialog; the action row stays pinned below */
    overflow-y: auto;
    background: var(--dialog-bg);
    color: var(--text);
    box-shadow: 0 12px 32px light-dark(#0002, #0005);
  }
  dialog::backdrop {
    /* the backdrop sits outside the page's color-scheme, so one tint for both themes */
    background: #0005;
  }
  /* Save and Cancel stay in reach when the dialog has to scroll */
  dialog :global(.actions) {
    position: sticky;
    bottom: 0;
    padding: 12px 0 20px;
    background: var(--dialog-bg);
  }
</style>
