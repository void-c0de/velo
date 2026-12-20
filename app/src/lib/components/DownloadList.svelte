<script lang="ts">
  // Virtualisierte Liste: nur sichtbare Zeilen existieren im DOM, egal wie viele Downloads.
  import { tick, untrack } from "svelte";
  import { dl } from "$lib/downloads.svelte";
  import { keepsFocus, listFocus, rowOf } from "$lib/focus";
  import DownloadRow from "./DownloadRow.svelte";
  import EmptyState from "./EmptyState.svelte";

  const ROW = 72; // Zeile 68 px + 4 px Abstand
  const OVERSCAN = 6;

  let scroller: HTMLElement;
  let scrollTop = $state(0);
  let viewH = $state(600);

  const items = $derived(dl.visible);
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN));
  const last = $derived(Math.min(items.length, Math.ceil((scrollTop + viewH) / ROW) + OVERSCAN));
  const slice = $derived(items.slice(first, last));

  // Filter, Suche oder neue Liste: Ausgeblendetes fällt aus der Auswahl
  $effect(() => {
    void items;
    untrack(() => dl.trimSelection());
  });

  const rowEl = (id: number | null) => scroller.querySelector<HTMLElement>(`.row[data-id="${id}"]`);

  /** Erste dieser Zeilen, die gerade da ist, sonst die Liste selbst: die Tasten wirken dort genauso */
  function focusRow(...ids: (number | null)[]) {
    (ids.map(rowEl).find((el) => el) ?? scroller).focus({ preventScroll: true });
  }

  /** Zeile, in der der Fokus zuletzt war */
  let held: number | null = null;

  function onFocusIn(e: FocusEvent) {
    const row = rowOf(e.target);
    held = row?.id ?? null;
    listFocus.framed = row && e.target instanceof Element && e.target.matches(":focus-visible") ? row.id : null;
  }

  // Ordnet sich die Liste um, startet oder endet ein Download oder rollt die Zeile hinaus, geht
  // ihr Element oder ihr Knopf verloren. Der Fokus soll trotzdem in der Liste bleiben.
  $effect(() => {
    for (const { id, state } of slice) void [state, dl.pending[id], dl.starting[id]];
    if (held !== null && document.activeElement === document.body) focusRow(held, untrack(() => dl.selected));
  });

  // Zeile in den sichtbaren Bereich holen, der Fokus geht mit
  $effect(() => {
    const id = dl.reveal?.id ?? null;
    const still = dl.reveal?.still;
    const i = untrack(() => items.findIndex((it) => it.id === id));
    if (i < 0) return;
    if (still) return focusRow(id);
    const top = i * ROW;
    if (top < scroller.scrollTop) scroller.scrollTop = top;
    else if (top + ROW > scroller.scrollTop + scroller.clientHeight) scroller.scrollTop = top + ROW - scroller.clientHeight;
    // Nicht auf das Scroll-Ereignis warten: die Zeile muss gleich da sein, um den Fokus zu nehmen
    scrollTop = scroller.scrollTop;
    // Auch von einem Knopf weg: sonst lösen Enter und Leertaste wieder den alten Knopf aus
    if (!keepsFocus(document.activeElement)) tick().then(() => focusRow(id));
  });
</script>

<!-- Wer mit der Maus woanders hinklickt, will den Fokus nicht zurück -->
<svelte:window onfocusin={onFocusIn} onpointerdowncapture={() => (held = null)} />

<!-- Klick ins Leere hebt die Auswahl auf, mit der Tastatur geht das mit Esc -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<div
  class="list"
  role="group"
  aria-label="Downloads"
  tabindex="-1"
  bind:this={scroller}
  bind:clientHeight={viewH}
  onscroll={() => (scrollTop = scroller.scrollTop)}
  onclick={(e) => e.target === scroller && (dl.selected = null)}
>
  {#if items.length === 0}
    <EmptyState />
  {:else}
    <div class="spacer" style:height="{items.length * ROW}px">
      {#each slice as item, i (item.id)}
        <div class="slot" style:transform="translateY({(first + i) * ROW}px)">
          <DownloadRow {item} />
        </div>
      {/each}
    </div>
  {/if}
</div>

<style>
  .list {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 10px 12px 0;
  }
  .list:focus-visible {
    outline-offset: -2px;
  }
  .spacer {
    position: relative;
  }
  .slot {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    transition: transform 380ms var(--ease);
  }
</style>
