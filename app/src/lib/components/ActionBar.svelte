<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { freshClick } from "$lib/focus";
  import { bytes } from "$lib/format";
  import { clearText, tally } from "$lib/listactions";
  import { startedBytes } from "$lib/removal";
  import { selectedText, summarize } from "$lib/selection";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import Icon from "./Icon.svelte";
  import SortMenu from "./SortMenu.svelte";

  // Bei Filter oder Suche nur das Sichtbare
  const t = $derived(tally(dl.listed));
  const busy = $derived(dl.bulk !== null);
  const partial = $derived(startedBytes(dl.listed));
  const m = $derived(tally(dl.markedItems));
  const [picked, size] = $derived(selectedText(summarize(dl.markedItems)));

  const only = $derived(dl.scoped ? " " + tr("Nur das, was gerade zu sehen ist.") : "");

  let ask: ConfirmDialog;

  function clearAll() {
    if (t.total === 1 && t.done === 1) void dl.clearList(true);
    else ask.show();
  }

  // Unter dem Zeiger liegt nach dem Wechsel der Leiste plötzlich ein anderer Knopf
  let switched = 0;
  $effect.pre(() => {
    void dl.multi;
    switched = performance.now();
  });
  const meant = (e: MouseEvent) => freshClick(e, performance.now() - switched);
</script>

{#snippet action(label: string, short: string, icon: string, title: string, enabled: boolean, run: () => void)}
  <button {title} aria-label={label} disabled={busy || !enabled} onclick={(e) => meant(e) && run()}>
    <Icon name={icon} size={14} /><span class="long">{label}</span><span class="short">{short}</span>
  </button>
{/snippet}

<!-- Immer da, sonst wird die erste Meldung nicht vorgelesen. Ohne Größe, die ändert sich ständig. -->
<span class="sr-only" aria-live="polite">{dl.multi ? picked : ""}</span>
{#if dl.multi}
  <div class="actionbar" role="group" aria-label={tr("Aktionen für die Auswahl")}>
    <span class="picked num"><b>{picked}</b><span class="size">&nbsp;· {size}</span></span>
    {@render action(tr("Fortsetzen"), tr("Fortsetzen"), "play", tr("Ausgewählte fortsetzen"), m.resumable > 0, () => dl.resumeMarked())}
    {@render action(tr("Pausieren"), tr("Pausieren"), "pause", tr("Ausgewählte pausieren"), m.pausable > 0, () => dl.pauseMarked())}
    {@render action(tr("Entfernen"), tr("Entfernen"), "trash", tr("Ausgewählte aus der Liste entfernen, fertige Dateien bleiben (Entf)"), true, () => dl.removeSelected())}
    <button class="drop" title={tr("Auswahl aufheben (Esc)")} aria-label={tr("Auswahl aufheben")} onclick={() => (dl.selected = null)}><Icon name="close" size={14} /></button>
  </div>
{:else if dl.items.length > 0}
  <div class="actionbar" role="group" aria-label={tr(dl.scoped ? "Aktionen für die sichtbaren Einträge" : "Aktionen für die ganze Liste")}>
    {#if dl.scoped}<span class="scope">{tr("Sichtbare:")}</span>{/if}
    {@render action(tr(dl.scoped ? "Fortsetzen" : "Alle fortsetzen"), tr("Fortsetzen"), "play", tr("Pausierte und fehlgeschlagene Downloads fortsetzen.") + only, t.resumable > 0, () => dl.resumeAll())}
    {@render action(tr(dl.scoped ? "Pausieren" : "Alle pausieren"), tr("Pausieren"), "pause", tr("Laufende und wartende Downloads pausieren.") + only, t.pausable > 0, () => dl.pauseAll())}
    <span class="grow"></span>
    {@render action(tr("Fertige entfernen"), tr("Fertige"), "done", tr("Fertige Einträge entfernen, die Dateien bleiben.") + only, t.done > 0, () => dl.clearList(false))}
    {@render action(tr(dl.scoped ? "Entfernen" : "Liste leeren"), tr(dl.scoped ? "Entfernen" : "Leeren"), "trash", tr("Alle Einträge entfernen, fertige Dateien bleiben.") + only, t.total > 0, clearAll)}
    <button class="drop" title={tr("Download-Ordner öffnen")} aria-label={tr("Download-Ordner öffnen")} onclick={(e) => meant(e) && dl.openFolder()}><Icon name="folder" size={14} /></button>
    <SortMenu />
  </div>
{/if}

<ConfirmDialog bind:this={ask} title={tr(dl.scoped ? "Sichtbare Einträge entfernen?" : "Liste leeren?")} confirm={tr(dl.scoped ? "Entfernen" : "Liste leeren")} disabled={busy || t.total === 0} onconfirm={() => dl.clearList(true)}>
  <p>{clearText(t)}</p>
  {#if dl.scoped && dl.items.length > t.total}<p class="keep">{tr("Ausgeblendete Einträge bleiben.")}</p>{/if}
  {#if partial > 0}<p>{tr("Angefangenes ({size}) wird gelöscht.", { size: bytes(partial) })}</p>{/if}
  {#if t.done > 0}<p class="keep">{tr("Fertige Dateien bleiben auf der Platte.")}</p>{/if}
</ConfirmDialog>

<style>
  .actionbar {
    display: flex;
    align-items: center;
    gap: 6px;
    flex-shrink: 0;
    padding: 0 16px 10px 6px;
  }
  .actionbar > button {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: 12.5px;
    white-space: nowrap;
    color: var(--text-dim);
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    transition: background 150ms var(--ease), color 150ms var(--ease), opacity 150ms var(--ease);
  }
  .actionbar > button:hover:not(:disabled) {
    color: var(--text);
    background: var(--fill-3);
  }
  .actionbar > button:disabled {
    opacity: 0.4;
  }
  .grow {
    flex: 1;
  }
  .picked {
    flex: 1;
    min-width: 0;
    padding-left: 8px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .scope {
    padding-left: 8px;
    font-size: 12.5px;
    white-space: nowrap;
    color: var(--text-dim);
  }
  .picked b {
    font-weight: 600;
  }
  .size {
    color: var(--text-dim);
  }
  .short {
    display: none;
  }
  @container main (max-width: 640px) {
    .long {
      display: none;
    }
    .short {
      display: inline;
    }
  }
  /* Die Größe steht auch im Detailfeld */
  @container main (max-width: 560px) {
    .size {
      display: none;
    }
  }
  /* Sehr schmal (Detailfeld offen): nur der Text */
  @container main (max-width: 460px) {
    .picked {
      padding-left: 2px;
    }
    /* Steht dann nur im Tooltip und in der Rückfrage */
    .scope {
      display: none;
    }
    .actionbar > button {
      padding: 0 8px;
    }
    .actionbar > button:not(.drop) :global(svg) {
      display: none;
    }
  }
  /* Schwebende Karten bei kleinstem Fenster mit Detailfeld */
  @container main (max-width: 400px) {
    .actionbar {
      gap: 3px;
    }
    .actionbar > button {
      padding: 0 6px;
      font-size: 12px;
    }
  }
  /* Neben der Leiste „Aussehen“: Symbole statt Text, sonst liegen Ordner und Sortierung darunter */
  @container main (max-width: 340px) {
    .short {
      display: none;
    }
    .actionbar > button {
      padding: 0 8px;
    }
    .actionbar > button:not(.drop) :global(svg) {
      display: block;
    }
  }
  .keep {
    color: var(--text-dim);
  }
</style>
