<script lang="ts">
  // Minimieren, Maximieren, Schließen. Aussehen und Seite tauscht der Baustein „controls“.
  import { tr } from "$lib/i18n.svelte";

  interface Props {
    maximized?: boolean;
    onminimize?: () => void;
    onmaximize?: () => void;
    onclose?: () => void;
  }
  let { maximized = false, onminimize, onmaximize, onclose }: Props = $props();
</script>

<div class="controls">
  <button aria-label={tr("Minimieren")} onclick={onminimize}>
    <svg viewBox="0 0 10 10"><path d="M1 5h8" /></svg>
  </button>
  <button class:restore={maximized} aria-label={tr(maximized ? "Verkleinern" : "Maximieren")} onclick={onmaximize}>
    {#if maximized}
      <svg viewBox="0 0 10 10"><path d="M3 1h6v6M1 3h6v6H1z" /></svg>
    {:else}
      <svg viewBox="0 0 10 10"><path d="M1 1h8v8H1z" /></svg>
    {/if}
  </button>
  <button class="close" aria-label={tr("Schließen")} onclick={onclose}>
    <svg viewBox="0 0 10 10"><path d="M1 1l8 8M9 1l-8 8" /></svg>
  </button>
</div>

<style>
  .controls {
    /* Rot und Weiß von Windows, in jedem Theme gleich */
    --close: #c42b1c;
    --on-close: #ffffff;
    display: flex;
    height: 100%;
  }
  .controls button {
    width: 46px;
    height: 100%;
    border: 0;
    background: transparent;
    color: var(--text-dim);
    display: grid;
    place-items: center;
    transition: background 120ms ease, color 120ms ease;
  }
  .controls button:hover {
    background: var(--control-hover);
    color: var(--text);
  }
  .controls button:active {
    opacity: 0.7;
  }
  .controls button:focus-visible {
    outline-offset: -3px;
  }
  .controls button.close:hover {
    background: var(--close);
    color: var(--on-close);
  }
  .controls svg {
    width: 10px;
    height: 10px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1;
  }
</style>
