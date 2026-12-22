<script lang="ts">
  import { explain } from "$lib/errors";
  import { i18n, num, tr } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { bytes, eta, kindOf, percent } from "$lib/format";
  import { freshClick } from "$lib/focus";
  import { canStartNow, pausable } from "$lib/listactions";
  import { finishedText, waitingText } from "$lib/listview";
  import type { Item } from "$lib/types";
  import Icon from "./Icon.svelte";
  import RowShell from "./RowShell.svelte";

  let { item }: { item: Item } = $props();

  const live = $derived(dl.live[item.id]);
  const pct = $derived(item.state === "done" ? 100 : percent(item.done, item.size));
  const spd = $derived(item.state === "running" ? (live?.speed ?? 0) : 0);
  const reaction = $derived(dl.reaction(item.id));
  const locked = $derived(!!dl.pending[item.id]);
  const missing = $derived(dl.files.isMissing(item));
  const selected = $derived(dl.marked.has(item.id));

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

<RowShell
  id={item.id}
  name={item.filename}
  kind={kindOf(item.filename)}
  state={item.state}
  {pct}
  {spd}
  sub={sub()}
  subTitle={item.state === "failed" ? sub() : undefined}
  {missing}
  mark={selected ? "all" : "none"}
  solo={selected && !dl.multi}
  ondouble={() => dl.activate()}
>
  {#snippet actions()}
    {#if item.state === "running" || item.state === "queued"}
      {#if canStartNow(item) && !dl.starting[item.id]}
        <button class="icon-btn" title={tr("Jetzt starten")} aria-label={tr("Jetzt starten")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.startNow(item.id))}><Icon name="play" /></button>
      {/if}
      <button class="icon-btn" title={tr("Pausieren")} aria-label={tr("Pausieren")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.pause(item.id))}><Icon name="pause" /></button>
    {:else if item.state === "paused"}
      {#if pausable(item)}
        <button class="icon-btn" title={tr("Pausieren")} aria-label={tr("Pausieren")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.pause(item.id))}><Icon name="pause" /></button>
      {/if}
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
  {/snippet}
</RowShell>
