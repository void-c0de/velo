<script lang="ts">
  // Auswahl für einen Baustein: je Wert eine echte Probe. Überfahren zeigt ihn in der App, Klick übernimmt.
  import { onDestroy } from "svelte";
  import { BLOCK_NAMES } from "$lib/blocknames";
  import { tr } from "$lib/i18n.svelte";
  import { BLOCKS, type Block, type Blocks } from "$lib/themes/blocks";
  import { theme } from "$lib/themes/theme.svelte";
  import FileIcon from "./FileIcon.svelte";
  import Icon from "./Icon.svelte";
  import ProgressBar from "./ProgressBar.svelte";
  import SpeedGraph from "./SpeedGraph.svelte";
  import ThemeCard from "./ThemeCard.svelte";
  import WindowButtons from "./WindowButtons.svelte";

  let { block, marked = false }: { block: Block; marked?: boolean } = $props();

  const names = $derived(BLOCK_NAMES[block]);
  const values = $derived(BLOCKS[block] as readonly string[]);
  /** Eigene Wahl. null: wie im Theme. */
  const own = $derived(theme.swapped.includes(block) ? theme.settings.own[block]! : null);
  const inherited = $derived(theme.inherited[block]);

  const label = (value: string) => {
    const n = (names.values as Record<string, string | { l: string }>)[value];
    return typeof n === "string" ? n : tr(n.l);
  };

  /** Bausteine, die man nur am ganzen Fenster sieht */
  const WHOLE: Block[] = ["palette", "tone", "scene", "glass", "layout", "density"];
  /** Kleine Proben, vier nebeneinander */
  const SMALL: Block[] = ["primary", "button", "tool", "bar", "fileicon", "icons", "corners"];
  function whole(value: string): Blocks {
    const b = { ...theme.settled, [block]: value } as Blocks;
    // Glas sieht man nur an Scheiben, hinter denen etwas liegt
    if (block === "glass") Object.assign(b, { layout: b.layout === "classic" ? "floating" : b.layout, scene: b.scene === "window" || b.scene === "plain" ? "wallpaper" : b.scene });
    return b;
  }
  const CURVE = [9, 12, 15, 13, 11, 14, 18, 20, 17, 14, 15, 19, 22, 20, 16, 13, 15, 19, 21, 18, 16, 19, 22, 21].flatMap((v, i, a) => [0, 1, 2, 3, 4].map((k) => v + (((a[i + 1] ?? v) - v) * k) / 5));

  // Nur echte Mausbewegung zählt (pointermove), sonst probierte schon das Scrollen alles aus, was unter den Zeiger gerät.
  // Kurz warten: Wer nur darüberfährt, soll nicht jede Möglichkeit aufblitzen sehen
  let timer: ReturnType<typeof setTimeout> | undefined;
  let over: string | null = null;
  function show(value: string | null) {
    if (value === over) return;
    over = value;
    clearTimeout(timer);
    timer = setTimeout(() => theme.preview(block, value), value === null ? 0 : 70);
  }
  function take(value: string | null) {
    clearTimeout(timer);
    theme.swap(block, value);
  }
  onDestroy(() => {
    clearTimeout(timer);
    theme.preview(block, null);
  });
</script>

<div class="part" class:marked data-part={block} role="radiogroup" aria-labelledby="part-{block}">
  <div class="name" id="part-{block}">{tr(names.label)}{#if own !== null}<span class="own" title={tr("Selbst gewählt")}></span>{/if}</div>
  <div class="grid" class:small={SMALL.includes(block)}>
    {@render option(null, inherited, tr("Wie im Theme"))}
    {#each values as v (v)}{@render option(v, v, label(v))}{/each}
  </div>
</div>

{#snippet option(value: string | null, shown: string, text: string)}
  <label class="opt" class:sel={own === value} onpointermove={() => show(value ?? inherited)} onpointerleave={() => show(null)}>
    <input type="radio" name="part-{block}" checked={own === value} onchange={() => take(value)} />
    <span class="box" class:whole={WHOLE.includes(block)} inert aria-hidden="true">{@render sample(shown)}</span>
    <span class="text">{text}</span>
  </label>
{/snippet}

{#snippet sample(v: string)}
  {#if WHOLE.includes(block)}
    <ThemeCard height={64} zoom={0.31} blocks={whole(v)} accent={block !== "palette" && theme.swapped.includes("accent") ? theme.settings.own.accent : null} />
  {:else}
    <span class="probe" {...{ [`data-${block}`]: v }}>
      {#if block === "primary"}
        <span class="btn primary">{tr("Laden")}</span>
      {:else if block === "button"}
        <span class="btn">{tr("Planen")}</span>
      {:else if block === "tool"}
        <span class="icon-btn"><Icon name="gear" /></span>
      {:else if block === "field"}
        <input class="field" value="https://…" readonly tabindex="-1" />
      {:else if block === "toggle"}
        <span class="check"><input type="checkbox" checked tabindex="-1" /></span><input type="range" value="60" tabindex="-1" />
      {:else if block === "popup"}
        <span class="menu"><span class="line"></span><span class="line short"></span></span>
      {:else if block === "row"}
        <span class="row selected solo"><FileIcon kind="video" size={26} /><span class="lines"><span class="line"></span><span class="line short"></span></span></span>
      {:else if block === "bar"}
        <span class="bars"><ProgressBar pct={64} state="running" /><ProgressBar pct={100} state="done" /></span>
      {:else if block === "fileicon"}
        <FileIcon kind="archive" size={28} /><FileIcon kind="audio" size={28} />
      {:else if block === "nav"}
        <span class="entry"><span class="pill" style="left:0;right:0"></span><Icon name="down" /><span class="word">{tr("Aktiv")}</span></span>
      {:else if block === "graph"}
        <span class="curve"><SpeedGraph data={CURVE} height={38} sample /></span>
      {:else if block === "controls"}
        <span class="titlebar" style="position:relative;inset:auto;height:30px;width:100%;padding:0;justify-content:center"><WindowButtons /></span>
      {:else if block === "corners"}
        <span class="btn">{tr("Laden")}</span>
      {:else if block === "font"}
        <span class="font">Velo 123</span>
      {:else if block === "icons"}
        <Icon name="folder" size={20} /><Icon name="gear" size={20} />
      {/if}
    </span>
  {/if}
{/snippet}

<style>
  .part {
    border-radius: 12px;
    transition: box-shadow 250ms var(--ease), background 250ms var(--ease);
  }
  .part.marked {
    background: var(--accent-soft);
    box-shadow: 0 0 0 8px var(--accent-soft);
    outline: 1.5px solid var(--accent);
    outline-offset: 7px;
  }
  .name {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-bottom: 7px;
    font-weight: 600;
  }
  .own {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--accent);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px 7px;
  }
  .grid.small {
    grid-template-columns: repeat(4, minmax(0, 1fr));
  }
  .opt {
    position: relative;
    display: block;
    min-width: 0;
  }
  .opt > input {
    position: absolute;
    inset: 0;
    margin: 0;
    opacity: 0;
  }
  .box {
    display: grid;
    align-items: center;
    height: 50px;
    overflow: hidden;
    border-radius: 10px;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    transition: box-shadow 140ms var(--ease), background 140ms var(--ease);
  }
  .box.whole {
    height: 64px;
    overflow: visible;
    background: none;
    box-shadow: 0 0 0 1px var(--stroke);
    border-radius: 8px;
  }
  .opt:hover .box {
    box-shadow: inset 0 0 0 1px var(--text-faint);
  }
  .opt:hover .box.whole {
    box-shadow: 0 0 0 1.5px var(--text-faint);
  }
  .opt.sel .box {
    box-shadow: inset 0 0 0 2px var(--accent);
  }
  .opt.sel .box.whole {
    box-shadow: 0 0 0 1px var(--dialog), 0 0 0 3px var(--accent);
  }
  .opt:has(:focus-visible) .box {
    outline: 2px solid var(--text);
    outline-offset: 3px;
  }
  .text {
    display: block;
    margin-top: 5px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    text-align: center;
    font-size: 11.5px;
    color: var(--text-dim);
  }
  .opt.sel .text {
    font-weight: 600;
    color: var(--text);
  }

  /* Vier nebeneinander: „Wie im Theme“ soll ganz hineinpassen */
  .small .text {
    font-size: 11px;
    letter-spacing: -0.025em;
  }

  /* Proben */
  .probe {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 6px;
    min-width: 0;
    height: 100%;
    padding: 0 9px;
    color: var(--text);
  }
  .small .probe:not([data-bar]) {
    padding: 0 4px;
  }
  .probe[data-corners="round"] {
    --radius: 10px;
  }
  .field {
    width: 100%;
    min-width: 0;
    height: 28px;
    padding: 0 8px;
    border: 0;
    border-radius: 8px;
    font-size: 12px;
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
  .check {
    display: flex;
  }
  .check input {
    width: 16px;
    height: 16px;
    margin: 0;
    accent-color: var(--accent);
  }
  .probe input[type="range"] {
    appearance: none;
    flex: 1;
    min-width: 0;
    width: 0;
    height: 4px;
    margin: 0;
    border-radius: 4px;
    background: var(--fill-3);
  }
  .probe input[type="range"]::-webkit-slider-thumb {
    appearance: none;
    width: 14px;
    height: 14px;
    border-radius: 50%;
    background: linear-gradient(135deg, var(--accent), var(--accent-2));
    box-shadow: 0 2px 8px var(--knob);
  }
  .menu {
    position: static;
    display: grid;
    min-width: 0;
    gap: 6px;
    width: 72px;
    padding: 9px;
    border-radius: 9px;
    background: var(--pop);
    box-shadow: 0 6px 16px color-mix(in srgb, var(--shade) 30%, transparent), inset 0 0 0 1px var(--stroke-2);
  }
  .line {
    display: block;
    height: 4px;
    border-radius: 2px;
    background: var(--text-dim);
  }
  .line.short {
    width: 60%;
    background: var(--text-faint);
  }
  .probe[data-row] {
    padding: 0 5px;
  }
  .row {
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    height: 40px;
    padding: 0 7px;
    border-radius: var(--radius);
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
  }
  .lines {
    flex: 1;
    display: grid;
    gap: 5px;
  }
  .bars {
    flex: 1;
    display: grid;
    gap: 7px;
  }
  .entry {
    position: relative;
    display: flex;
    align-items: center;
    gap: 7px;
    width: 100%;
    height: 32px;
    padding: 0 6px 0 10px;
    font-size: 12px;
  }
  .word {
    position: relative;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .pill {
    position: absolute;
    inset: 0;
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
  .curve {
    flex: 1;
    min-width: 0;
  }
  .probe[data-controls] {
    padding: 0;
    overflow: hidden;
  }
  .titlebar {
    display: flex;
    align-items: center;
  }
  .probe[data-controls] :global(.controls) {
    margin: 0;
    padding: 0;
  }
  .probe[data-controls="windows"] :global(.controls button) {
    width: 31px;
  }
  .font {
    font-size: 15px;
    font-weight: 600;
    white-space: nowrap;
  }
  .probe[data-font="system"] {
    font-family: "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
    letter-spacing: normal;
  }
</style>
