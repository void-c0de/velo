// Mehrfachauswahl: was Klicks und Tasten aus der Auswahl machen. `order` ist immer das, was
// gerade zu sehen ist, von oben nach unten.

import { tr } from "./i18n.svelte";
import { bytes } from "./format";
import { neighbor, survivor } from "./listactions";
import type { DlState, Item } from "./types";

export interface Selection {
  /** aktuelle Zeile, immer eine der markierten */
  readonly current: number | null;
  /** hier beginnt ein Bereich mit Umschalt */
  readonly anchor: number | null;
  readonly marked: ReadonlySet<number>;
}

export type Mods = Partial<Pick<KeyboardEvent, "ctrlKey" | "shiftKey">>;

export const NONE: Selection = { current: null, anchor: null, marked: new Set() };

export const pick = (id: number): Selection => ({ current: id, anchor: id, marked: new Set([id]) });

/** Die nächste markierte Zeile unter `from`, sonst die darüber. */
function nearest(order: number[], from: number | null, marked: Set<number>): number | null {
  return survivor(order, from, new Set(order.filter((id) => !marked.has(id)))) ?? marked.values().next().value ?? null;
}

function toggle(s: Selection, id: number, order: number[]): Selection {
  const marked = new Set(s.marked);
  if (!marked.delete(id)) return { current: id, anchor: id, marked: marked.add(id) };
  if (!marked.size) return NONE;
  const current = s.current !== null && marked.has(s.current) ? s.current : nearest(order, id, marked);
  return { current, anchor: current, marked };
}

/** Bereich vom Anfang bis `id`. `add`: die bisher markierten bleiben dabei. */
function range(s: Selection, id: number, order: number[], add = false): Selection {
  const from = [s.anchor, s.current].find((x) => x !== null && order.includes(x)) ?? id;
  const a = order.indexOf(from), b = order.indexOf(id);
  return { current: id, anchor: from, marked: new Set([...(add ? s.marked : []), ...order.slice(Math.min(a, b), Math.max(a, b) + 1)]) };
}

/** Klick: nur dieser. Strg: dazu oder weg. Umschalt: Bereich. Beides: Bereich dazu. */
export function byClick(s: Selection, id: number, order: number[], { ctrlKey = false, shiftKey = false }: Mods): Selection {
  if (shiftKey) return range(s, id, order, ctrlKey);
  return ctrlKey ? toggle(s, id, order) : pick(id);
}

/** Genau diese markieren. Die aktuelle Zeile bleibt, wenn sie dabei ist. */
export function markOnly(s: Selection, ids: number[]): Selection {
  if (!ids.length) return NONE;
  const current = s.current !== null && ids.includes(s.current) ? s.current : ids[0];
  return { current, anchor: current, marked: new Set(ids) };
}

/** Pfeile, Umschalt+Pfeil, Strg+A, Esc. Null, wenn die Taste nicht zur Auswahl gehört. */
export function byKey(s: Selection, order: number[], e: Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey">): Selection | null {
  if (e.altKey) return null;
  if (e.key === "Escape") return NONE;
  if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "a") return markOnly(s, order);
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return null;
  const to = neighbor(order, s.current, e.key === "ArrowDown" ? 1 : -1);
  if (to === null) return NONE;
  return e.shiftKey ? range(s, to, order) : pick(to);
}

/** Auf das Sichtbare kürzen. `before`: was vorher zu sehen war, für die nächste aktuelle Zeile. */
export function trim(s: Selection, before: number[], order: number[]): Selection {
  const visible = new Set(order);
  const marked = new Set([...s.marked].filter((id) => visible.has(id)));
  if (marked.size === s.marked.size) return s;
  if (!marked.size) return NONE;
  const current = s.current !== null && marked.has(s.current) ? s.current : nearest(before, s.current, marked);
  return { current, anchor: s.anchor !== null && visible.has(s.anchor) ? s.anchor : current, marked };
}

// ---- Zusammenfassung ----

export interface Summary {
  count: number;
  /** Summe der bekannten Größen */
  size: number;
  /** Einträge ohne bekannte Größe */
  unknown: number;
  /** nur Zustände, die vorkommen */
  states: [DlState, number][];
}

const STATES: DlState[] = ["running", "queued", "paused", "failed", "done"];

export function summarize(items: Pick<Item, "state" | "size" | "done">[]): Summary {
  const n = (state: DlState) => items.filter((i) => i.state === state).length;
  return {
    count: items.length,
    size: items.reduce((sum, i) => sum + (i.size ?? i.done), 0),
    unknown: items.filter((i) => i.size === null && i.state !== "done").length,
    states: STATES.map((s): [DlState, number] => [s, n(s)]).filter(([, count]) => count > 0),
  };
}

/** „12 ausgewählt“ und „8,40 GB“ */
export function selectedText({ count, size, unknown }: Summary): [string, string] {
  return [tr("{n} ausgewählt", { n: count }), !unknown ? bytes(size) : size ? tr("mind. {size}", { size: bytes(size) }) : tr("Größe unbekannt")];
}
