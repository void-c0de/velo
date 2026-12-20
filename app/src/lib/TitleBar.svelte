<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  import { getCurrentWindow } from "@tauri-apps/api/window";

  const win = getCurrentWindow();
  let maximized = $state(false);

  $effect(() => {
    win.isMaximized().then((m) => (maximized = m));
    const un = win.onResized(async () => (maximized = await win.isMaximized()));
    return () => {
      un.then((f) => f());
    };
  });
</script>

<header class="titlebar" data-tauri-drag-region>
  <div class="brand" data-tauri-drag-region>
    <svg class="logo" viewBox="0 0 24 24" aria-hidden="true">
      <defs>
        <linearGradient id="lg" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stop-color="var(--accent)" />
          <stop offset="1" stop-color="var(--accent-2)" />
        </linearGradient>
      </defs>
      <path d="M4 5l8 14 8-14" fill="none" stroke="url(#lg)" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
    <span data-tauri-drag-region>Velo</span>
  </div>
  <div class="controls">
    <button aria-label={tr("Minimieren")} onclick={() => win.minimize()}>
      <svg viewBox="0 0 10 10"><path d="M1 5h8" /></svg>
    </button>
    <button aria-label={tr(maximized ? "Verkleinern" : "Maximieren")} onclick={() => win.toggleMaximize()}>
      {#if maximized}
        <svg viewBox="0 0 10 10"><path d="M3 1h6v6M1 3h6v6H1z" /></svg>
      {:else}
        <svg viewBox="0 0 10 10"><path d="M1 1h8v8H1z" /></svg>
      {/if}
    </button>
    <button class="close" aria-label={tr("Schließen")} onclick={() => win.close()}>
      <svg viewBox="0 0 10 10"><path d="M1 1l8 8M9 1l-8 8" /></svg>
    </button>
  </div>
</header>

<style>
  .titlebar {
    height: 40px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-left: 14px;
    user-select: none;
    flex-shrink: 0;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: 8px;
    font-weight: 600;
    letter-spacing: 0.02em;
    color: var(--text);
  }
  .logo {
    width: 18px;
    height: 18px;
  }
  .controls {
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
    background: rgba(255, 255, 255, 0.08);
    color: var(--text);
  }
  .controls button.close:hover {
    background: #c42b1c;
    color: #fff;
  }
  .controls svg {
    width: 10px;
    height: 10px;
    fill: none;
    stroke: currentColor;
    stroke-width: 1;
  }
</style>
