<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import WindowButtons from "./components/WindowButtons.svelte";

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
  <WindowButtons {maximized} onminimize={() => win.minimize()} onmaximize={() => win.toggleMaximize()} onclose={() => win.close()} />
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
</style>
