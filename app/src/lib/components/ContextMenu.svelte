<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Rechtsklick, Menütaste und Umschalt+F10. Das Menü des Browsers gibt es nur in Textfeldern.
  import { tick } from "svelte";
  import { dl } from "$lib/downloads.svelte";
  import { dialogOpen, isTyping, menu } from "$lib/focus";
  import { menuPosition, type Action } from "$lib/menu";

  let root = $state<HTMLElement>();
  const close = () => (dl.menu = null);
  const outside = (e: Event) => !(e.target instanceof Node && root?.contains(e.target));

  // Erst wenn die Größe bekannt ist, steht fest, ob es umklappt
  $effect(() => {
    if (!dl.menu || !root) return;
    const { x, y } = menuPosition(dl.menu, { w: root.offsetWidth, h: root.offsetHeight }, { w: innerWidth, h: innerHeight });
    root.style.left = `${x}px`;
    root.style.top = `${y}px`;
  });

  function onContextMenu(e: MouseEvent) {
    if (isTyping(e)) return;
    e.preventDefault();
    if (dialogOpen() || !(e.target instanceof Element)) return;
    const list = document.querySelector<HTMLElement>(".list");
    const byKey = e.button !== 2;
    const noRow = e.target === document.body || e.target === list;
    let row = e.target.closest<HTMLElement>(".row[data-id]");
    let id = row ? Number(row.dataset.id) : null;
    // Taste ohne Fokus auf einer Zeile: die ausgewählte Zeile
    if (byKey && noRow && dl.markedItems.length) {
      id = dl.selected;
      row = document.querySelector<HTMLElement>(`.row[data-id="${id}"]`);
    }
    if (!list || (id === null && !list.contains(e.target))) return;
    const at = { x: e.clientX, y: e.clientY };
    if (byKey) {
      const r = (row ?? list).getBoundingClientRect();
      at.x = r.left + 56;
      at.y = r.top + 40;
    }
    // Dorthin geht der Fokus nach dem Schließen zurück
    row?.focus({ preventScroll: true });
    dl.openMenu(at, id);
  }

  const run: Record<Action, (ids: number[]) => unknown> = {
    open: ([id]) => dl.openFile(id),
    folder: ([id]) => dl.showInFolder(id),
    extract: (ids) => dl.openArchive(ids),
    // Nicht `dl.selected`: Sind alle Teile einzeln markiert, ist das einer davon
    fold: () => dl.markedPack && dl.toggleFold(dl.markedPack.id),
    start: ([id]) => dl.startNow(id),
    pause: (ids) => dl.pauseItems(ids),
    resume: (ids) => dl.resumeItems(ids),
    reload: (ids) => dl.requestReload(ids),
    top: (ids) => dl.move(ids, "top"),
    up: (ids) => dl.move(ids, "up"),
    down: (ids) => dl.move(ids, "down"),
    bottom: (ids) => dl.move(ids, "bottom"),
    relocate: (ids) => dl.files.askMove(ids),
    rename: ([id]) => dl.files.askRename(id),
    stopmove: (ids) => dl.files.cancel(ids),
    archive: ([id]) => withItem(id, (it) => dl.selectArchive(it)),
    copy: (ids) => dl.copyLinks(ids),
    remove: (ids) => dl.requestRemoval(ids, { follow: true }),
    delete: (ids) => dl.requestRemoval(ids, { files: true, follow: true }),
    all: () => dl.selectAll(),
    downloads: () => dl.openFolder(),
  };

  function withItem(id: number, f: (it: (typeof dl.items)[number]) => void) {
    const it = dl.items.find((i) => i.id === id);
    if (it) f(it);
  }

  async function choose(action: Action, ids: number[]) {
    close();
    // Erst geht der Fokus zur Zeile zurück, dann darf ein Dialog ihn nehmen
    await tick();
    run[action](ids);
  }
</script>

<svelte:window
  oncontextmenu={onContextMenu}
  onpointerdown={(e) => dl.menu && outside(e) && close()}
  onscrollcapture={(e) => dl.menu && outside(e) && close()}
  onkeydown={(e) => e.key === "Escape" && close()}
  onresize={close}
  onblur={close}
/>

{#if dl.menu}
  {@const { entries, ids } = dl.menu}
  <div
    class="menu context"
    role="menu"
    tabindex="-1"
    aria-label={ids.length > 1 ? tr("Aktionen für {n} Einträge", { n: ids.length }) : tr(ids.length ? "Aktionen für den Eintrag" : "Aktionen für die Liste")}
    bind:this={root}
    use:menu={close}
    onfocusout={(e) => e.relatedTarget instanceof Node && !root?.contains(e.relatedTarget) && close()}
  >
    {#each entries as group, i (i)}
      {#if i > 0}<hr />{/if}
      {#each group as entry (entry.id)}
        <button role="menuitem" onclick={() => choose(entry.id, ids)}>{entry.label}{#if entry.keys}<kbd aria-hidden="true">{entry.keys}</kbd>{/if}</button>
      {/each}
    {/each}
  </div>
{/if}
