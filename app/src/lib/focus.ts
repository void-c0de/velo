// Fokus und Tastatur rund um Dialoge.

/** Svelte-Action: Dialog bekommt den Fokus und gibt ihn beim Schließen zurück. */
export function modal(node: HTMLElement) {
  const before = document.activeElement as HTMLElement | null;
  node.tabIndex = -1;
  node.focus({ preventScroll: true });
  return {
    destroy() {
      if (before?.isConnected) before.focus({ preventScroll: true });
    },
  };
}

/** Natives `<dialog>` offen? Es liegt immer über allen anderen. */
export const nativeDialogOpen = () => !!document.querySelector("dialog[open]");

/** Dialog oder Menü offen? Dann gehören Tasten nicht der Liste. */
export const dialogOpen = () => !!document.querySelector('dialog[open], [role="dialog"], [role="menu"]');

const FIELD = "input, textarea, select, [contenteditable]";

const within = (e: Event, selector: string) => e.target instanceof Element && !!e.target.closest(selector);

const NO_TEXT = ["checkbox", "radio", "range", "button", "submit", "reset", "file", "image", "color"];

/** Schreibt gerade in ein Textfeld? Nur das nimmt Strg+V selbst entgegen. */
export function isTyping(e: Event): boolean {
  const t = e.target as HTMLInputElement | null;
  return !!t && (t.isContentEditable || t.tagName === "TEXTAREA" || (t.tagName === "INPUT" && !NO_TEXT.includes(t.type)));
}

/** Auf einem Bedienfeld, das Pfeile, Entf und Leertaste selbst braucht (auch Kästchen und Auswahl) */
export const inField = (e: Event) => within(e, FIELD);
/** In der Leiste „Aussehen“: Entf und Pfeile gelten dort nicht der Liste */
export const inPanel = (e: Event) => within(e, "[data-pick-ignore]");
/** Hier bleibt der Fokus, auch wenn sich die Auswahl ändert */
export const keepsFocus = (el: Element | null) => !!el?.closest(`${FIELD}, dialog, [role="dialog"], [role="menu"]`);
export const onButton = (e: Event) => within(e, "button, a");

/** So lange zählt nach einem Wechsel der Knöpfe kein Mausklick */
const SETTLE_MS = 400;

/**
 * Klick, der wirklich diesem Knopf gilt. Liegt plötzlich ein anderer Knopf unter dem Zeiger,
 * trifft ihn sonst der zweite Klick eines Doppelklicks. `since`: Zeit seit dem letzten Wechsel.
 */
export const freshClick = (e: Pick<MouseEvent, "detail">, since = Infinity) => e.detail === 0 || (e.detail === 1 && since >= SETTLE_MS);

/** Tastaturfokus in der Liste. `framed`: Zeile mit sichtbarem Rahmen, auch auf einem ihrer Knöpfe. */
export const listFocus = { framed: null as number | null };

/** Zeile der Liste, in der das Element liegt */
export function rowOf(el: EventTarget | null): { id: number; self: boolean } | null {
  const row = el instanceof Element ? el.closest<HTMLElement>(".row[data-id]") : null;
  return row && { id: Number(row.dataset.id), self: row === el };
}

/** F5 und Strg+R laden die Seite neu. Im fertigen Programm ginge dabei der Zustand verloren. */
export const isReload = (e: Pick<KeyboardEvent, "key" | "ctrlKey">) => e.key === "F5" || (e.ctrlKey && e.key.toLowerCase() === "r");

/** Ziel der Pfeiltasten in einem Menü mit `count` Einträgen, null bei anderen Tasten */
export function menuStep(key: string, index: number, count: number): number | null {
  if (!count) return null;
  switch (key) {
    case "ArrowDown": return (index + 1) % count;
    case "ArrowUp": return index <= 0 ? count - 1 : index - 1;
    case "Home": return 0;
    case "End": return count - 1;
    default: return null;
  }
}

/** Svelte-Action für `role="menu"`: Pfeile, Pos1, Ende. Esc und Tab schließen, der Fokus geht zurück. */
export function menu(node: HTMLElement, close: () => void) {
  const before = document.activeElement as HTMLElement | null;
  const entries = () => [...node.querySelectorAll<HTMLElement>('[role^="menuitem"], input')];
  (node.querySelector<HTMLElement>('[aria-checked="true"]') ?? entries()[0])?.focus({ preventScroll: true });
  const onKey = (e: KeyboardEvent) => {
    e.stopPropagation();
    // Ein Textfeld braucht seine Tasten selbst, nur hinaus geht es wie sonst
    if (isTyping(e) && !["Escape", "Tab", "ArrowUp", "ArrowDown"].includes(e.key)) return;
    // Strg+A markierte sonst den Text der ganzen Seite
    if (e.ctrlKey) e.preventDefault();
    if (e.key === "Escape" || e.key === "Tab") {
      e.preventDefault();
      close();
      return;
    }
    const list = entries();
    const to = menuStep(e.key, list.indexOf(document.activeElement as HTMLElement), list.length);
    if (to === null) return;
    e.preventDefault();
    list[to].focus({ preventScroll: true });
  };
  node.addEventListener("keydown", onKey);
  return {
    destroy() {
      node.removeEventListener("keydown", onKey);
      // Wer woanders hingeklickt hat, behält dort den Fokus
      const now = document.activeElement;
      if ((!now || now === document.body || node.contains(now)) && before?.isConnected) before.focus({ preventScroll: true });
    },
  };
}
