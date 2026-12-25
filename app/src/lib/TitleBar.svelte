<script lang="ts">
  import { getCurrentWindow } from "@tauri-apps/api/window";
  import WindowButtons from "./components/WindowButtons.svelte";
  import { theme } from "./themes/theme.svelte";
  import { closeWindow, dragWindow, minimizeWindow, pressed, zoneOf } from "./themes/window";

  const win = getCurrentWindow();
  let maximized = $state(false);

  $effect(() => {
    win.isMaximized().then((m) => (maximized = m));
    const un = win.onResized(async () => (maximized = await win.isMaximized()));
    return () => {
      un.then((f) => f());
    };
  });

  // Im Vollbild sind die Ecken eckig
  $effect(() => void (theme.maximized = maximized));

  // Mit Wackeln zieht Velo das Fenster selbst, ohne bleibt es bei Tauri
  const wobble = $derived(theme.settings.wobble);
  const region = $derived(wobble ? undefined : "");

  function press(e: MouseEvent) {
    const action = pressed({ button: e.button, detail: e.detail, zone: zoneOf(e.target, e.clientY) }, { wobble, floating: theme.blocks.layout === "floating" });
    if (!action) return;
    e.preventDefault();
    if (action === "maximize") void win.toggleMaximize();
    else void (action === "wobble" ? dragWindow() : win.startDragging());
  }
</script>

<!-- mousedown wie bei Tauri selbst: Nur dort steht in detail, der wievielte Klick es ist -->
<svelte:window onmousedown={press} />

<header class="titlebar" data-tauri-drag-region={region}>
  <div class="brand" data-tauri-drag-region={region}>
    <svg class="logo" viewBox="0 0 24 24" aria-hidden="true">
      <defs>
        <linearGradient id="lg" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stop-color="var(--accent)" />
          <stop offset="1" stop-color="var(--accent-2)" />
        </linearGradient>
      </defs>
      <path d="M4 5l8 14 8-14" fill="none" stroke="url(#lg)" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
    <span data-tauri-drag-region={region}>Velo</span>
  </div>
  <WindowButtons {maximized} onminimize={minimizeWindow} onmaximize={() => win.toggleMaximize()} onclose={closeWindow} />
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
