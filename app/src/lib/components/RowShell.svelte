<script module lang="ts">
  /** Zeile, in der ein Doppelklick begann: rückt eine andere nach, trifft er sie nicht */
  let clicked = 0;
</script>

<script lang="ts">
  // Aufbau und Aussehen einer Zeile, gleich für einzelne Downloads und Pakete.
  import { tick, type Snippet } from "svelte";
  import { num } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { onButton } from "$lib/focus";
  import { speed } from "$lib/format";
  import { enter, pop, shine } from "$lib/motion";
  import type { DlState, Kind } from "$lib/types";
  import FileIcon from "./FileIcon.svelte";
  import Icon from "./Icon.svelte";

  interface Props {
    /** Zeilennummer, bei Paketen negativ */
    id: number;
    name: string;
    kind: Kind;
    state: DlState;
    /** Wirklich alles fertig? Bei Paketen zeigt `state` nur die sichtbaren Teile. */
    complete?: boolean;
    pct: number;
    /** Bytes pro Sekunde */
    spd: number;
    sub: string;
    subTitle?: string;
    /** Fällt neben dem Namen auf */
    note?: string;
    noteTitle?: string;
    /** Datei ist weg */
    missing: boolean;
    mark: "all" | "some" | "none";
    /** Einzige ausgewählte Zeile */
    solo: boolean;
    /** nur bei Paketen */
    expanded?: boolean;
    ondouble: () => void;
    /** nur bei Paketen: Knopf zum Aufklappen */
    fold?: Snippet;
    actions: Snippet;
  }
  let { id, name, kind, state: now, complete, pct, spd, sub, subTitle, note, noteTitle, missing, mark, solo, expanded, ondouble, fold, actions }: Props = $props();

  let checkEl = $state<HTMLElement>();
  let shineEl = $state<HTMLElement>();
  const ready = $derived(complete ?? now === "done");
  let prev: boolean | null = null;

  // Animation nur beim Wechsel auf "fertig", nicht beim ersten Anzeigen
  $effect(() => {
    const s = ready;
    if (prev === false && s) {
      tick().then(() => {
        pop(checkEl ?? null);
        shine(shineEl ?? null);
      });
    }
    prev = s;
  });
</script>

<!-- Die Tasten verteilt das Fenster, siehe keys.ts -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  class="row {now}"
  class:selected={mark === "all"}
  class:missing
  class:solo
  data-id={id}
  role="button"
  tabindex="0"
  aria-pressed={mark === "some" ? "mixed" : mark === "all"}
  aria-expanded={expanded}
  use:enter
  onclickcapture={(e) => e.detail <= 1 && (clicked = id)}
  onclick={(e) => clicked === id && dl.click(id, e)}
  ondblclick={(e) => clicked === id && !e.ctrlKey && !e.shiftKey && !onButton(e) && ondouble()}
>
  <div class="shine" bind:this={shineEl}></div>
  <FileIcon {kind} />
  <div class="main">
    <div class="top">
      <span class="name" title={name}>{name}</span>
      {#if note}<span class="note num" title={noteTitle}>{note}</span>{/if}
      {#if now === "running"}
        <span class="spd num">{speed(spd)}</span>
      {:else if now === "done" && !missing}
        <span class="ok" bind:this={checkEl}><Icon name="check" size={15} /></span>
      {/if}
    </div>
    <div class="sub num" title={subTitle}>{sub}</div>
    <div class="bar" aria-hidden="true">
      <div class="fill" style:transform="scaleX({pct / 100})"></div>
    </div>
  </div>
  <div class="pct num">{now === "done" ? "" : `${num(pct, pct < 10 ? 1 : 0)} %`}</div>
  {@render fold?.()}
  <div class="actions">{@render actions()}</div>
</div>

<style>
  .row {
    position: relative;
    display: flex;
    align-items: center;
    gap: 14px;
    height: 68px;
    padding: 0 12px 0 14px;
    border-radius: var(--radius-lg);
    overflow: hidden;
    transition: background 180ms var(--ease), box-shadow 180ms var(--ease);
  }
  .row:hover {
    background: var(--fill-1);
  }
  .row.selected {
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
  }
  /* Mehrere markiert: deutlich von der Zeile unter der Maus zu unterscheiden */
  .row.selected:not(.solo) {
    background: var(--accent-soft);
  }
  .row.missing .name,
  .row.missing .bar {
    opacity: 0.5;
  }
  .shine {
    position: absolute;
    inset: 0;
    pointer-events: none;
    opacity: 0;
    background: linear-gradient(100deg, transparent 30%, rgba(93, 211, 158, 0.16) 50%, transparent 70%);
  }
  .main {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 5px;
  }
  .top {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  .name {
    flex: 1;
    min-width: 0;
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .note {
    flex: none;
    font-size: 12px;
    font-weight: 600;
    color: var(--bad);
  }
  .spd {
    font-size: 12.5px;
    font-weight: 600;
    color: var(--accent);
  }
  .ok {
    color: var(--ok);
    display: grid;
  }
  .sub {
    font-size: 12px;
    color: var(--text-dim);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .failed .sub {
    color: var(--bad);
  }
  .bar {
    position: relative;
    height: 4px;
    border-radius: 4px;
    background: var(--fill-2);
    overflow: hidden;
  }
  .fill {
    position: absolute;
    inset: 0;
    transform-origin: left;
    border-radius: 4px;
    background: linear-gradient(90deg, var(--accent), var(--accent-2));
    /* glättet die Sprünge zwischen den 30-Hz-Updates */
    transition: transform 200ms linear;
    will-change: transform;
  }
  .running .fill::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(90deg, transparent, rgba(255, 255, 255, 0.45), transparent);
    background-size: 40% 100%;
    background-repeat: no-repeat;
    animation: sweep 1.6s var(--ease) infinite;
  }
  @keyframes sweep {
    from {
      background-position: -60% 0;
    }
    to {
      background-position: 160% 0;
    }
  }
  .done .fill {
    background: linear-gradient(90deg, var(--ok), #4fc3c9);
    opacity: 0.55;
  }
  .paused .fill,
  .queued .fill {
    background: var(--text-faint);
  }
  .failed .fill {
    background: var(--bad);
  }
  .pct {
    width: 52px;
    text-align: right;
    font-size: 12px;
    color: var(--text-dim);
  }
  .actions {
    display: flex;
    justify-content: flex-end;
    gap: 2px;
    min-width: 126px; /* vier Knöpfe, damit die Prozente untereinander stehen */
    opacity: 0;
    transform: translateX(6px);
    transition: opacity 160ms var(--ease), transform 160ms var(--ease);
  }
  .row:hover .actions,
  .row:focus-within .actions,
  .row.solo .actions {
    opacity: 1;
    transform: none;
  }
  /* Schmal: der Name bekommt den Platz, die Knöpfe legen sich beim Überfahren darüber */
  @container main (max-width: 560px) {
    .pct {
      display: none;
    }
    .actions {
      position: absolute;
      right: 8px;
      min-width: 0;
      padding: 2px;
      border-radius: 10px;
      background: rgba(44, 46, 62, 0.97);
    }
    .row.solo:not(:hover, :focus-within) .actions {
      opacity: 0;
    }
  }
</style>
