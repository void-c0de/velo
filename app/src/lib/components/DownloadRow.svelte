<script module lang="ts">
  /** Zeile, in der ein Doppelklick begann: rückt eine andere nach, trifft er sie nicht */
  let clicked = 0;
</script>

<script lang="ts">
  import { tick } from "svelte";
  import { explain } from "$lib/errors";
  import { i18n, num, tr } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { bytes, eta, kindOf, percent, speed } from "$lib/format";
  import { freshClick, onButton } from "$lib/focus";
  import { canStartNow } from "$lib/listactions";
  import { finishedText, waitingText } from "$lib/listview";
  import { enter, pop, shine } from "$lib/motion";
  import type { Item } from "$lib/types";
  import FileIcon from "./FileIcon.svelte";
  import Icon from "./Icon.svelte";

  let { item }: { item: Item } = $props();

  const live = $derived(dl.live[item.id]);
  const pct = $derived(item.state === "done" ? 100 : percent(item.done, item.size));
  const spd = $derived(item.state === "running" ? (live?.speed ?? 0) : 0);
  const kind = $derived(kindOf(item.filename));
  const reaction = $derived(dl.reaction(item.id));
  const locked = $derived(!!dl.pending[item.id]);
  const missing = $derived(dl.files.isMissing(item));
  const selected = $derived(dl.marked.has(item.id));

  let checkEl = $state<HTMLElement>();
  let shineEl = $state<HTMLElement>();
  let prev: string | null = null;

  // Animation nur beim Wechsel auf "fertig", nicht beim ersten Anzeigen
  $effect(() => {
    const s = item.state;
    if (prev !== null && s === "done" && prev !== "done") {
      tick().then(() => {
        pop(checkEl ?? null);
        shine(shineEl ?? null);
      });
    }
    prev = s;
  });

  function sub(): string {
    if (reaction) return reaction;
    const size = item.size;
    switch (item.state) {
      case "running": {
        const rest = size ? eta(size - item.done, spd) : "";
        return [
          tr("{done} von {size}", { done: bytes(item.done), size: bytes(size) }),
          live?.connections ? tr("{n} Verb.", { n: live.connections }) : "",
          rest ? tr("noch {rest}", { rest }) : "",
          item.pause_at != null ? tr("Pause ab {time}", { time: new Date(item.pause_at * 1000).toLocaleString(i18n.locale) }) : "",
        ].filter(Boolean).join("  ·  ");
      }
      case "done":
        if (missing) return tr("Datei nicht mehr da");
        return item.finished_at ? `${bytes(size)} · ${finishedText(item.finished_at, dl.clock)}` : bytes(size);
      case "paused":
        // Etwa ein abgelaufener Link: sagt, wie es weitergeht
        if (item.error) return explain(item.error);
        return tr("Pausiert · {done} von {size}", { done: bytes(item.done), size: bytes(size) }) + (item.resumable ? "" : " · " + tr("Server kann nicht fortsetzen"));
      case "queued":
        return waitingText(item, { place: dl.places.get(item.id), blocked: dl.net.blocked ? dl.net.interface : null, now: dl.clock });
      case "failed":
        return item.error ? explain(item.error) : tr("Fehler");
    }
  }
</script>

<!-- Die Tasten verteilt das Fenster, siehe keys.ts -->
<!-- svelte-ignore a11y_click_events_have_key_events -->
<div
  class="row {item.state}"
  class:selected
  class:missing
  class:solo={selected && !dl.multi}
  data-id={item.id}
  role="button"
  tabindex="0"
  aria-pressed={selected}
  use:enter
  onclickcapture={(e) => e.detail <= 1 && (clicked = item.id)}
  onclick={(e) => clicked === item.id && dl.click(item.id, e)}
  ondblclick={(e) => clicked === item.id && !e.ctrlKey && !e.shiftKey && !onButton(e) && dl.activate()}
>
  <div class="shine" bind:this={shineEl}></div>
  <FileIcon {kind} />
  <div class="main">
    <div class="top">
      <span class="name" title={item.filename}>{item.filename}</span>
      {#if item.state === "running"}
        <span class="spd num">{speed(spd)}</span>
      {:else if item.state === "done" && !missing}
        <span class="ok" bind:this={checkEl}><Icon name="check" size={15} /></span>
      {/if}
    </div>
    <div class="sub num" title={item.state === "failed" ? sub() : undefined}>{sub()}</div>
    <div class="bar" aria-hidden="true">
      <div class="fill" style:transform="scaleX({pct / 100})"></div>
    </div>
  </div>
  <div class="pct num">{item.state === "done" ? "" : `${num(pct, pct < 10 ? 1 : 0)} %`}</div>
  <div class="actions">
    {#if item.state === "running" || item.state === "queued"}
      {#if canStartNow(item) && !dl.starting[item.id]}
        <button class="icon-btn" title={tr("Jetzt starten")} aria-label={tr("Jetzt starten")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.startNow(item.id))}><Icon name="play" /></button>
      {/if}
      <button class="icon-btn" title={tr("Pausieren")} aria-label={tr("Pausieren")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.pause(item.id))}><Icon name="pause" /></button>
    {:else if item.state === "paused"}
      <button class="icon-btn" title={tr("Fortsetzen")} aria-label={tr("Fortsetzen")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.resume(item.id))}><Icon name="play" /></button>
    {:else if item.state === "failed"}
      <button class="icon-btn" title={tr("Erneut versuchen")} aria-label={tr("Erneut versuchen")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.resume(item.id))}><Icon name="retry" /></button>
    {:else if missing}
      <button class="icon-btn" title={tr("Neu laden")} aria-label={tr("Neu laden")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.requestReload([item.id]))}><Icon name="retry" /></button>
    {:else}
      <button class="icon-btn" title={tr("Öffnen")} aria-label={tr("Öffnen")} onclick={(e) => (e.stopPropagation(), dl.openFile(item.id))}><Icon name="open" /></button>
    {/if}
    <button class="icon-btn" title={tr("Im Ordner zeigen")} aria-label={tr("Im Ordner zeigen")} onclick={(e) => (e.stopPropagation(), dl.showInFolder(item.id))}><Icon name="folder" /></button>
    <button class="icon-btn" title={tr("Aus Liste entfernen")} aria-label={tr("Entfernen")} onclick={(e) => (e.stopPropagation(), freshClick(e) && dl.requestRemoval([item.id]))}><Icon name="close" /></button>
  </div>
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
