// Mehrfachauswahl: was Klicks und Tasten aus der Auswahl machen. `order` sind immer die Zeilen, die
// gerade zu sehen sind, von oben nach unten. Markiert werden Einträge: Eine Paketzeile steht für
// mehrere, `parts` liefert sie. Ohne `parts` ist jede Zeile ihr eigener Eintrag.

import { tr } from "./i18n.svelte";
import { bytes } from "./format";
import { neighbor, survivor } from "./listactions";
import type { DlState, Item } from "./types";

export interface Selection {
  /** aktuelle Zeile, mindestens einer ihrer Einträge ist markiert */
  readonly current: number | null;
  /** hier beginnt ein Bereich mit Umschalt */
  readonly anchor: number | null;
  readonly marked: ReadonlySet<number>;
}

export type Mods = Partial<Pick<KeyboardEvent, "ctrlKey" | "shiftKey">>;

export const NONE: Selection = { current: null, anchor: null, marked: new Set() };

/** Einträge einer Zeile */
export type Parts = (row: number) => readonly number[];

const itself: Parts = (id) => [id];

export const pick = (row: number, parts = itself): Selection => ({ current: row, anchor: row, marked: new Set(parts(row)) });

/** Sind diese Einträge markiert? */
export function markState(marked: ReadonlySet<number>, ids: readonly number[]): "all" | "some" | "none" {
  const n = ids.filter((id) => marked.has(id)).length;
  return !n ? "none" : n === ids.length ? "all" : "some";
}

/** Die nächste markierte Zeile unter `from`, sonst die darüber. `before`: Reihenfolge, in der `from` noch stand */
function nearest(before: number[], from: number | null, marked: ReadonlySet<number>, order: number[], parts: Parts): number | null {
  const left = new Set(order.filter((row) => markState(marked, parts(row)) !== "none"));
  const next = survivor(before, from, new Set(before.filter((row) => !left.has(row))));
  return next ?? left.values().next().value ?? marked.values().next().value ?? null;
}

/** Ist von einem Paket nur noch ein Teil markiert, gilt dieser Teil statt der Paketzeile. */
function lone(row: number | null, marked: ReadonlySet<number>, parts: Parts): number | null {
  const ids = row === null ? [] : parts(row);
  const hit = ids.filter((id) => marked.has(id));
  return ids.length > 1 && hit.length === 1 ? hit[0] : row;
}

function toggle(s: Selection, row: number, order: number[], parts: Parts): Selection {
  const ids = parts(row);
  if (markState(s.marked, ids) !== "all") return { current: row, anchor: row, marked: new Set([...s.marked, ...ids]) };
  const marked = new Set(s.marked);
  for (const id of ids) marked.delete(id);
  if (!marked.size) return NONE;
  const stays = s.current !== null && markState(marked, parts(s.current)) !== "none";
  const current = lone(stays ? s.current : nearest(order, row, marked, order, parts), marked, parts);
  return { current, anchor: current, marked };
}

/**
 * Bereich vom Anfang bis `row`. `add`: die bisher markierten bleiben dabei. Liegt der Kopf eines
 * offenen Pakets nur dazwischen, zählen seine Teile einzeln: Der Bereich kann vor dem letzten enden.
 */
function range(s: Selection, row: number, order: number[], parts: Parts, add = false): Selection {
  const from = [s.anchor, s.current].find((x) => x !== null && order.includes(x)) ?? row;
  const a = order.indexOf(from), b = order.indexOf(row);
  const rows = order.slice(Math.min(a, b), Math.max(a, b) + 1);
  const seen = new Set(order);
  const ids = rows.flatMap((r) => {
    const own = parts(r);
    const open = own[0] !== r && seen.has(own[0]);
    return open && r !== row && r !== from ? [] : own;
  });
  return { current: row, anchor: from, marked: new Set([...(add ? s.marked : []), ...ids]) };
}

/** Klick: nur dieser. Strg: dazu oder weg. Umschalt: Bereich. Beides: Bereich dazu. */
export function byClick(s: Selection, row: number, order: number[], { ctrlKey = false, shiftKey = false }: Mods, parts = itself): Selection {
  if (shiftKey) return range(s, row, order, parts, ctrlKey);
  return ctrlKey ? toggle(s, row, order, parts) : pick(row, parts);
}

/** Genau diese Zeilen markieren. Die aktuelle bleibt, wenn sie dabei ist. */
export function markOnly(s: Selection, rows: number[], parts = itself): Selection {
  if (!rows.length) return NONE;
  const current = s.current !== null && rows.includes(s.current) ? s.current : rows[0];
  return { current, anchor: current, marked: new Set(rows.flatMap(parts)) };
}

/** Pfeile, Umschalt+Pfeil, Strg+A, Esc. Null, wenn die Taste nicht zur Auswahl gehört. */
export function byKey(s: Selection, order: number[], e: Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey">, parts = itself): Selection | null {
  if (e.altKey) return null;
  if (e.key === "Escape") return NONE;
  if (e.ctrlKey && !e.shiftKey && e.key.toLowerCase() === "a") return markOnly(s, order, parts);
  if (e.key !== "ArrowDown" && e.key !== "ArrowUp") return null;
  const to = neighbor(order, s.current, e.key === "ArrowDown" ? 1 : -1);
  if (to === null) return NONE;
  return e.shiftKey ? range(s, to, order, parts) : pick(to, parts);
}

/**
 * Auf das Sichtbare kürzen. `before`: was vorher zu sehen war, für die nächste aktuelle Zeile.
 * Ein zugeklapptes Paket ist danach ganz oder gar nicht markiert, sonst träfe Entf einen Teil,
 * den niemand sieht. Ohne Änderung kommt `s` selbst zurück.
 */
export function trim(s: Selection, before: number[], order: number[], parts = itself): Selection {
  if (!s.marked.size) return s;
  const rows = new Set(order);
  const marked = new Set<number>();
  /** Einträge, die in einem zugeklappten Paket stecken */
  const inside = new Map<number, number>();
  for (const row of order) {
    const ids = parts(row);
    const closed = ids.length > 0 && !rows.has(ids[0]);
    if (closed) for (const id of ids) inside.set(id, row);
    const all = closed && markState(s.marked, ids) !== "none";
    for (const id of ids) if (all || s.marked.has(id)) marked.add(id);
  }
  if (!marked.size) return NONE;
  /** Zeile, in der `row` jetzt steckt */
  const home = (row: number | null) => (row === null || rows.has(row) ? row : (inside.get(row) ?? null));
  let current = home(s.current);
  if (current === null || markState(marked, parts(current)) === "none") current = nearest(before, s.current, marked, order, parts);
  current = lone(current, marked, parts);
  const anchor = lone(home(s.anchor), marked, parts) ?? current;
  const same = marked.size === s.marked.size && [...marked].every((id) => s.marked.has(id)) && current === s.current && anchor === s.anchor;
  return same ? s : { current, anchor, marked };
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
