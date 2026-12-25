<script lang="ts">
  // Virtualisierte Liste: nur sichtbare Zeilen existieren im DOM, egal wie viele Downloads.
  import { tick, untrack } from "svelte";
  import { dl } from "$lib/downloads.svelte";
  import { dropIndex, dropZone, edgeSpeed, movedEnough } from "$lib/drag";
  import { keepsFocus, listFocus, onButton, rowOf } from "$lib/focus";
  import { trn } from "$lib/i18n.svelte";
  import { queueOrder } from "$lib/order";
  import { dropRows, snapSlot, type Row } from "$lib/packs";
  import { ROW_STEP } from "$lib/themes/metrics";
  import { theme } from "$lib/themes/theme.svelte";
  import DownloadRow from "./DownloadRow.svelte";
  import EmptyState from "./EmptyState.svelte";
  import PackRow from "./PackRow.svelte";

  const ROW = $derived(ROW_STEP[theme.blocks.density]);
  const OVERSCAN = 6;

  let scroller: HTMLElement;
  let scrollTop = $state(0);
  let viewH = $state(600);

  const rows = $derived(dl.rows);
  const first = $derived(Math.max(0, Math.floor(scrollTop / ROW) - OVERSCAN));
  const last = $derived(Math.min(rows.length, Math.ceil((scrollTop + viewH) / ROW) + OVERSCAN));
  const slice = $derived(rows.slice(first, last));

  /** Einträge einer Zeile */
  const within = (row: Row) => (row.pack ? row.pack.parts : [row.item]);

  // Filter, Suche oder neue Liste: Ausgeblendetes fällt aus der Auswahl
  $effect(() => {
    void rows;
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
    for (const { id, state } of slice.flatMap(within)) void [state, dl.pending[id], dl.starting[id]];
    if (held !== null && document.activeElement === document.body) focusRow(held, untrack(() => dl.selected));
  });

  // Zeile in den sichtbaren Bereich holen, der Fokus geht mit
  $effect(() => {
    const id = dl.reveal?.id ?? null;
    const still = dl.reveal?.still;
    const i = untrack(() => rows.findIndex((row) => row.id === id));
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

  // ---- Zeilen ziehen ----
  // Mit Zeigerereignissen, nicht mit dem Ziehen des Browsers: Darauf wartet DropOverlay.

  /** Gedrückt, vielleicht wird daraus ein Ziehen. `refused`: geht hier nicht, schon gesagt. */
  let press: { id: number; x: number; y: number; refused?: boolean } | null = null;
  /** Nach dem Ziehen folgt noch ein Klick, der nichts auswählen soll */
  let swallow = false;
  /** Zeiger in der Höhe, ab dem oberen Rand der Liste */
  let pointerY = $state(0);
  let frame = 0;

  // Ein Paket zählt als Ganzes: Mitten hinein geht es nur mit seinen eigenen Teilen
  const queue = $derived(dl.drag ? queueOrder(dl.items) : []);
  const drop = $derived(dl.drag ? dropRows(rows, queue, [...dl.drag.ids]) : null);
  const zone = $derived(drop && dropZone(drop.anchors, new Set(drop.list)));
  const slot = $derived(drop && zone && snapSlot(dropIndex(pointerY + scrollTop, ROW, zone), drop.anchors));

  /** Wandert die Zeile mit? Bei einem Paket alles, was davon noch wartet. */
  const movable = $derived(new Set(queue));
  function lifted(row: Row): boolean {
    const ids = dl.drag && within(row).map((i) => i.id).filter((id) => movable.has(id));
    return !!ids?.length && ids.every((id) => dl.drag!.ids.has(id));
  }

  function onPointerDown(e: PointerEvent) {
    swallow = false;
    press = null;
    const row = rowOf(e.target);
    // Mit dem Finger rollt man, mit Strg und Umschalt wählt man aus
    if (row && e.button === 0 && e.pointerType !== "touch" && !e.ctrlKey && !e.shiftKey && !onButton(e)) press = { id: row.id, x: e.clientX, y: e.clientY };
  }

  function onPointerMove(e: PointerEvent) {
    // Außerhalb losgelassen
    if (!(e.buttons & 1)) press = null;
    if (!press) return;
    pointerY = e.clientY - scroller.getBoundingClientRect().top;
    if (dl.drag || press.refused || !movedEnough(e.clientX - press.x, e.clientY - press.y)) return;
    if (!dl.startDrag(press.id)) {
      press.refused = true;
      return;
    }
    swallow = true;
    // An der Liste, nicht an der Zeile: Die verschwindet beim Rollen
    scroller.setPointerCapture(e.pointerId);
    let last = performance.now();
    const roll = (now: number) => {
      scroller.scrollTop += (edgeSpeed(pointerY, scroller.clientHeight) * Math.min(now - last, 50)) / 1000;
      last = now;
      frame = requestAnimationFrame(roll);
    };
    frame = requestAnimationFrame(roll);
  }

  function endDrag(to: number | null) {
    press = null;
    cancelAnimationFrame(frame);
    void dl.endDrag(to);
  }

  function onDragKey(e: KeyboardEvent) {
    if (!dl.drag) return;
    // Solange gehören alle Tasten dem Ziehen
    e.preventDefault();
    e.stopPropagation();
    if (e.key === "Escape") endDrag(null);
  }

  $effect(() => () => endDrag(null));
</script>

<!-- Wer mit der Maus woanders hinklickt, will den Fokus nicht zurück -->
<svelte:window onfocusin={onFocusIn} onpointerdowncapture={() => (held = null)} onkeydowncapture={onDragKey} onblur={() => endDrag(null)} />

<!-- Klick ins Leere hebt die Auswahl auf, mit der Tastatur geht das mit Esc -->
<!-- svelte-ignore a11y_click_events_have_key_events, a11y_no_noninteractive_element_interactions -->
<div
  class="list"
  class:dragging={dl.drag}
  role="group"
  aria-label="Downloads"
  tabindex="-1"
  bind:this={scroller}
  bind:clientHeight={viewH}
  onscroll={() => (scrollTop = scroller.scrollTop)}
  onpointerdown={onPointerDown}
  onpointermove={onPointerMove}
  onpointerup={() => endDrag(slot)}
  onpointercancel={() => endDrag(null)}
  onlostpointercapture={() => endDrag(null)}
  onclickcapture={(e) => swallow && e.detail > 0 && (e.stopPropagation(), (swallow = false))}
  onclick={(e) => e.target === scroller && (dl.selected = null)}
>
  {#if rows.length === 0}
    <EmptyState />
  {:else}
    <div class="spacer" style:height="{rows.length * ROW}px">
      {#each slice as row, i (row.id)}
        <div class="slot" class:child={!row.pack && row.child} class:lifted={lifted(row)} style:transform="translateY({(first + i) * ROW}px)">
          {#if row.pack}
            <PackRow pack={row.pack} open={row.open} />
          {:else}
            <DownloadRow item={row.item} />
          {/if}
        </div>
      {/each}
      {#if dl.drag && slot !== null}
        <div class="insert" style:transform="translateY({slot * ROW - 3}px)">
          {#if dl.drag.ids.size > 1}<span class="num">{trn(dl.drag.ids.size, "{n} Download", "{n} Downloads")}</span>{/if}
        </div>
      {/if}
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
  .dragging {
    cursor: grabbing;
  }
  /* Die Zeilen darunter sollen nicht aufleuchten */
  .dragging .slot {
    pointer-events: none;
  }
  .lifted {
    opacity: 0.45;
  }
  .insert {
    position: absolute;
    top: 0;
    left: 6px;
    right: 6px;
    z-index: 2;
    height: 2px;
    border-radius: 2px;
    background: var(--accent);
    pointer-events: none;
  }
  .insert span {
    position: absolute;
    top: -10px;
    left: 10px;
    padding: 1px 8px;
    border-radius: 9px;
    font-size: 11.5px;
    font-weight: 600;
    color: var(--on-accent);
    background: var(--accent);
  }
  .slot {
    position: absolute;
    left: 0;
    right: 0;
    top: 0;
    transition: transform 380ms var(--ease);
  }
  /* Teil eines Pakets: eingerückt, eine feine Linie verbindet ihn mit den anderen */
  .child {
    padding-left: 34px;
  }
  .child::before {
    content: "";
    position: absolute;
    left: 32px;
    top: -4px;
    bottom: 0;
    width: 1px;
    background: var(--stroke-2);
  }
</style>
