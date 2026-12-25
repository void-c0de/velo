<script lang="ts">
  // Velo in klein, aus den echten Teilen: Jeder Baustein steht als Attribut am Rahmen, genau wie am <html>.
  // Ohne Leinwand und ohne Bilder, Hintergrund und Glas sind hier mit Verläufen nachempfunden.
  import type { Blocks } from "$lib/themes/blocks";
  import { accentVars } from "$lib/themes/color";
  import { windowRadius } from "$lib/themes/resolve";
  import FileIcon from "./FileIcon.svelte";
  import Icon from "./Icon.svelte";
  import ProgressBar from "./ProgressBar.svelte";
  import WindowButtons from "./WindowButtons.svelte";

  let { blocks, accent = null, height = 92, zoom = 0.42 }: { blocks: Blocks; accent?: string | null; height?: number; zoom?: number } = $props();

  const attrs = $derived(Object.fromEntries(Object.entries(blocks).map(([b, v]) => [`data-${b}`, v])));
  const style = $derived(Object.entries(accent ? accentVars(accent, blocks.tone) : {}).map(([k, v]) => `${k}:${v}`).join(";"));
</script>

<!-- Maße der Titelzeile stehen direkt am Element: Regeln für die echte Titelzeile gelten sonst auch hier -->
<div class="mini" {...attrs} {style} style:height="{height}px" style:--round="{windowRadius(blocks)}px" aria-hidden="true" inert>
  <div class="wall"></div>
  <div class="win" style:zoom>
    <div class="titlebar" style="position:relative;inset:auto;height:34px;padding:0 0 0 14px">
      <div class="brand"><span>Velo</span></div>
      <WindowButtons />
    </div>
    <div class="sheet">
      <div class="side plate">
        <div class="pill" style="left:8px;right:8px"></div>
        {#each ["all", "down", "done", "clock"] as icon, i (icon)}
          <div class="entry" class:on={!i}><Icon name={icon} /><i></i></div>
        {/each}
      </div>
      <div class="work">
        <div class="head">
          <input tabindex="-1" readonly />
          <div class="go"><Icon name="plus" /></div>
          <div class="icon-btn"><Icon name="gear" /></div>
        </div>
        <div class="rows plate">
          <div class="row selected solo">
            <FileIcon kind="video" />
            <div class="main"><i class="name"></i><i class="sub"></i><ProgressBar pct={62} state="paused" /></div>
          </div>
          <div class="row">
            <FileIcon kind="archive" />
            <div class="main"><i class="name short"></i><i class="sub"></i><ProgressBar pct={100} state="done" /></div>
          </div>
          <div class="row">
            <FileIcon kind="audio" />
            <div class="main"><i class="name"></i><i class="sub"></i><ProgressBar pct={30} state="queued" /></div>
          </div>
        </div>
      </div>
    </div>
  </div>
</div>

<style>
  .mini {
    position: relative;
    overflow: hidden;
    border-radius: 8px;
    background: var(--base);
    font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
    contain: strict;
  }
  /* „Rund“ hat keine eigene Datei und erbte sonst die Ecken des laufenden Themes */
  .mini[data-corners="round"] {
    --radius: 10px;
    --radius-lg: 14px;
    --panel-radius: 16px;
  }
  .wall {
    position: absolute;
    inset: 0;
  }
  [data-scene="wallpaper"] .wall,
  [data-scene="window"] .wall {
    background:
      radial-gradient(70% 90% at 88% 6%, color-mix(in srgb, var(--accent-2) 82%, var(--glint)), transparent 70%),
      radial-gradient(80% 90% at 6% 100%, color-mix(in srgb, var(--accent) 90%, var(--shade)), transparent 72%),
      radial-gradient(60% 70% at 60% 96%, color-mix(in srgb, var(--bad) 62%, var(--accent-2)), transparent 70%),
      color-mix(in srgb, var(--accent) 48%, var(--base));
  }
  [data-scene="aurora"] .wall {
    background:
      radial-gradient(120% 34% at 30% 22%, #2ef2a2cc, transparent 70%),
      radial-gradient(80% 40% at 88% 34%, #7a6bffb8, transparent 72%),
      radial-gradient(70% 60% at 62% 0%, #18c6c899, transparent 70%),
      linear-gradient(#071326, #0c2c3f 62%, #061018);
  }
  [data-scene="prisma"] .wall {
    background:
      linear-gradient(118deg, transparent 22%, #ff5fa24d 34%, #ffd36b59 39%, #54f0c84d 44%, #5b8cff59 50%, transparent 60%),
      linear-gradient(104deg, transparent 58%, #8a6bff40 70%, #4fd8ff4d 75%, transparent 84%),
      linear-gradient(135deg, #15151f, #030305 60%, #17131f);
  }
  [data-scene="rain"] .wall {
    background:
      radial-gradient(circle at 22% 66%, #ffb45ccc 0 5%, transparent 13%),
      radial-gradient(circle at 47% 80%, #ff6d5ab3 0 4%, transparent 12%),
      radial-gradient(circle at 76% 62%, #6bc7ffb3 0 5%, transparent 14%),
      radial-gradient(circle at 92% 84%, #ffd98ab3 0 4%, transparent 11%),
      linear-gradient(#26384d, #101b29);
  }
  /* Tönung zwischen Szene und Inhalt, je nach Glassorte und Ton */
  .win {
    --veil: 52%;
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: color-mix(in srgb, var(--base) var(--veil), transparent);
  }
  [data-scene="window"] .win {
    --veil: 76%;
  }
  [data-scene="plain"] .win {
    background: radial-gradient(120% 90% at 85% -10%, color-mix(in srgb, var(--accent) 14%, transparent), transparent 60%), var(--base);
  }
  :is([data-scene="aurora"], [data-scene="prisma"], [data-scene="rain"]) .win {
    --veil: 8%;
  }
  [data-tone="light"]:is([data-scene="aurora"], [data-scene="prisma"], [data-scene="rain"]) .win {
    --veil: 56%;
  }
  [data-glass="gloss"]:not([data-scene="plain"]) .win {
    background: linear-gradient(color-mix(in srgb, var(--glint) 62%, transparent), color-mix(in srgb, var(--glint) 14%, transparent) 26px, transparent 27px), color-mix(in srgb, var(--base) 26%, transparent);
  }
  .titlebar {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex: none;
  }
  .brand {
    display: flex;
    align-items: center;
    font-weight: 600;
    font-size: 15px;
  }
  .sheet {
    flex: 1;
    min-height: 0;
    display: flex;
    overflow: hidden;
  }
  .side {
    position: relative;
    flex: none;
    width: 104px;
    padding: 6px 8px;
  }
  .pill {
    position: absolute;
    top: 6px;
    height: 32px;
    border-radius: 8px;
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
  .pill::before {
    content: "";
    position: absolute;
    left: 0;
    top: 8px;
    width: 3px;
    height: 16px;
    border-radius: 3px;
    background: linear-gradient(var(--accent), var(--accent-2));
  }
  .entry {
    position: relative;
    display: flex;
    align-items: center;
    gap: 8px;
    height: 32px;
    margin-bottom: 3px;
    padding: 0 10px;
    color: var(--text-dim);
  }
  .entry.on {
    color: var(--text);
  }
  i {
    display: block;
    height: 7px;
    border-radius: 4px;
    background: currentColor;
    opacity: 0.6;
  }
  .entry i {
    flex: 1;
  }
  .work {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 7px;
    padding: 4px 8px 8px;
  }
  .head input {
    flex: 1;
    min-width: 0;
    height: 32px;
    border: 0;
    border-radius: 9px;
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
  .go {
    display: grid;
    place-items: center;
    width: 46px;
    height: 32px;
    border-radius: 8px;
    color: var(--on-accent);
    background: linear-gradient(120deg, var(--accent), var(--accent-2));
  }
  .rows {
    flex: 1;
    min-height: 0;
    overflow: hidden;
    padding: 0 6px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 14px;
    height: 68px;
    padding: 0 14px;
    border-radius: var(--radius-lg);
  }
  .row.selected {
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .name {
    width: 78%;
    height: 9px;
    opacity: 0.9;
  }
  .name.short {
    width: 54%;
  }
  .sub {
    width: 40%;
    opacity: 0.35;
  }

  /* Aufbau */
  [data-layout="floating"] .sheet {
    gap: 9px;
    padding: 0 9px 9px;
  }
  [data-layout="floating"] .rows {
    padding: 6px;
  }
  [data-layout="floating"] .plate {
    border-radius: var(--panel-radius, 16px);
  }
  [data-layout="floating"] .head {
    padding-inline: 0;
  }
  [data-layout="framed"] .sheet {
    margin: 0 8px 8px;
    border-radius: calc(var(--panel-radius, 10px) * 0.8);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
  [data-layout="framed"] .side {
    border-right: 1px solid var(--stroke);
  }
  [data-layout="framed"] .head {
    padding: 7px 8px;
    border-bottom: 1px solid var(--stroke);
  }

  /* Glassorten: Deckkraft der Scheiben und ihre Lichtkante */
  .mini {
    --plate: 0%;
    --edge: transparent;
  }
  .mini[data-glass="soft"] {
    --plate: 50%;
    --edge: color-mix(in srgb, var(--glint) 22%, transparent);
  }
  .mini[data-glass="liquid"] {
    --plate: 26%;
    --edge: color-mix(in srgb, var(--glint) 48%, transparent);
  }
  .mini[data-glass="gloss"] {
    --plate: 93%;
    --edge: color-mix(in srgb, var(--glint) 60%, transparent);
  }
  .mini[data-glass="solid"] {
    --plate: 100%;
    --edge: var(--stroke-2);
  }
  .mini[data-glass="solid"][data-layout="classic"] .win {
    background: var(--base);
  }
  [data-layout="floating"]:not([data-glass="none"]) .plate,
  [data-layout="framed"]:not([data-glass="none"]) .sheet {
    background: color-mix(in srgb, var(--panel) var(--plate), transparent);
    box-shadow: inset 0 0 0 1.5px var(--edge);
  }
  [data-layout="floating"][data-glass="liquid"] .plate {
    background: linear-gradient(150deg, color-mix(in srgb, var(--glint) 20%, transparent), transparent 38%, transparent 74%, color-mix(in srgb, var(--glint) 12%, transparent)), color-mix(in srgb, var(--panel) var(--plate), transparent);
  }
</style>
