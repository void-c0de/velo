<script lang="ts">
  // Mehrteiliges Archiv als eine Zeile. Alle Befehle gelten für die sichtbaren Teile.
  import { explain } from "$lib/errors";
  import { tr, trn } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { freshClick } from "$lib/focus";
  import { waitingText } from "$lib/listview";
  import { firstWaiting, needLink, packBytes, packCounts, packSpeed, packState, packText, type Pack } from "$lib/packs";
  import Icon from "./Icon.svelte";
  import RowShell from "./RowShell.svelte";

  let { pack, open }: { pack: Pack; open: boolean } = $props();

  // Getrennt, damit neue Bytes nicht auch die Zähler neu rechnen
  const parts = $derived(pack.parts);
  const ids = $derived(parts.map((i) => i.id));
  const now = $derived(packState(parts));
  const counts = $derived(packCounts(parts, (i) => dl.files.isMissing(i)));
  const size = $derived(packBytes(parts));
  const spd = $derived(packSpeed(parts, dl.live));
  const mark = $derived(dl.markState(pack.id));
  const locked = $derived(dl.bulk !== null);
  const expired = $derived(needLink(parts));
  const hints = $derived([...new Set(expired.map((i) => explain(i.error)))]);
  const errors = $derived([...new Set(parts.flatMap((i) => (i.state === "failed" && i.error ? [explain(i.error)] : []))), ...hints]);
  const note = $derived(
    [
      counts.failed && trn(counts.failed, "Fehler bei {n} Teil", "Fehler bei {n} Teilen"),
      expired.length && trn(expired.length, "{n} Teil braucht einen neuen Link", "{n} Teile brauchen einen neuen Link"),
    ].filter(Boolean).join(" · "),
  );
  // Solange etwas lädt, verdeckt ein Teil, der gerade erst startet, nicht den Fortschritt
  const reaction = $derived(
    parts.filter((i) => now !== "running" || i.state === "running").map((i) => dl.reaction(i.id)).find((text) => text) ?? null,
  );
  const waiting = $derived.by(() => {
    const next = now === "queued" ? firstWaiting(parts, dl.places) : null;
    return next ? waitingText(next, { place: dl.places.get(next.id), blocked: dl.net.blocked ? dl.net.interface : null, now: dl.clock }) : "";
  });
  const sub = $derived(reaction ?? packText(now, counts, size, { total: pack.total, speed: spd, waiting, hint: hints[0], finished: parts.map((i) => i.finished_at), clock: dl.clock }));
</script>

<RowShell
  id={pack.id}
  name={pack.name}
  kind="archive"
  state={now}
  complete={!dl.unfinishedPacks.has(pack.id)}
  pct={size.pct}
  {spd}
  {sub}
  note={note || undefined}
  noteTitle={errors.join("\n") || undefined}
  missing={now === "done" && counts.missing > 0}
  {mark}
  solo={!open && mark === "all" && dl.markedPack?.id === pack.id}
  expanded={open}
  ondouble={() => dl.toggleFold(pack.id)}
>
  {#snippet fold()}
    <button class="fold" class:open title={tr(open ? "Teile ausblenden" : "Teile anzeigen")} aria-label={tr(open ? "Teile ausblenden" : "Teile anzeigen")} onclick={(e) => (e.stopPropagation(), dl.toggleFold(pack.id))}><Icon name="chevron" size={13} /></button>
  {/snippet}
  {#snippet actions()}
    {#if counts.resumable}
      {@const label = tr(counts.resumable === counts.failed ? "Erneut versuchen" : "Fortsetzen")}
      <button class="icon-btn" title={label} aria-label={label} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.resumeItems(ids))}><Icon name={counts.resumable === counts.failed ? "retry" : "play"} /></button>
    {/if}
    {#if counts.pausable}
      <button class="icon-btn" title={tr("Pausieren")} aria-label={tr("Pausieren")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.pauseItems(ids))}><Icon name="pause" /></button>
    {/if}
    {#if now === "done" && counts.missing}
      <button class="icon-btn" title={tr("Neu laden")} aria-label={tr("Neu laden")} disabled={locked} onclick={(e) => (e.stopPropagation(), dl.requestReload(parts.filter((i) => dl.files.isMissing(i)).map((i) => i.id)))}><Icon name="retry" /></button>
    {/if}
    <button class="icon-btn" title={tr("Im Ordner zeigen")} aria-label={tr("Im Ordner zeigen")} onclick={(e) => (e.stopPropagation(), dl.showInFolder(ids[0]))}><Icon name="folder" /></button>
    <button class="icon-btn" title={tr("Aus Liste entfernen")} aria-label={tr("Entfernen")} disabled={locked} onclick={(e) => (e.stopPropagation(), freshClick(e) && dl.requestRemoval(ids))}><Icon name="close" /></button>
  {/snippet}
</RowShell>

<style>
  /* Im linken Rand, damit die Symbole aller Zeilen untereinander stehen */
  .fold {
    position: absolute;
    left: 0;
    top: 0;
    bottom: 0;
    width: 24px;
    padding-right: 10px;
    display: grid;
    place-items: center;
    color: var(--text-faint);
    transition: color 150ms var(--ease);
  }
  .fold:hover,
  .fold.open {
    color: var(--text);
  }
  .fold:focus-visible {
    outline-offset: -3px;
  }
  .fold :global(svg) {
    transition: transform 260ms var(--ease);
  }
  .fold.open :global(svg) {
    transform: rotate(90deg);
  }
</style>
