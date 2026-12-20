// Reihenfolge der Warteschlange. Der Kern kennt nur „vor Eintrag X“ (null = ans Ende), hier
// wird daraus jeder Schritt. Laufendes und Fertiges hat keinen Platz, den man ändern kann.

import { byPlace } from "./listview";
import type { Item } from "./types";

export type Move = "top" | "up" | "down" | "bottom";

export const MOVES: Move[] = ["top", "up", "down", "bottom"];

export interface Plan {
  /** wandern als Block, in dieser Reihenfolge */
  ids: number[];
  before: number | null;
}

export const queueOrder = (items: Pick<Item, "id" | "state" | "position">[]): number[] =>
  items.filter((i) => i.state !== "running" && i.state !== "done").sort(byPlace).map((i) => i.id);

/** Wie `place` im Kern: gibt es `before` nicht mehr, kommt der Block nach vorn. */
export function applyMove(order: number[], ids: number[], before: number | null): number[] {
  const block = new Set(ids);
  const rest = order.filter((id) => !block.has(id));
  const at = before === null ? rest.length : Math.max(0, rest.indexOf(before));
  return [...rest.slice(0, at), ...ids, ...rest.slice(at)];
}

/**
 * `order`: ganze Warteschlange, `visible`: was zu sehen ist. Ein Schritt geht immer am
 * sichtbaren Nachbarn vorbei, sonst bliebe scheinbar alles stehen. Null, wenn sich nichts ändert.
 */
export function planMove(order: number[], visible: Iterable<number>, wanted: number[], to: Move): Plan | null {
  const block = new Set(wanted);
  const ids = order.filter((id) => block.has(id));
  if (!ids.length) return null;
  /** Erster nach `id`, der nicht mitwandert */
  const behind = (id: number) => order.slice(order.indexOf(id) + 1).find((x) => !block.has(x)) ?? null;
  const shown = new Set(visible);
  const seen = order.filter((id) => shown.has(id) || block.has(id));
  const last = ids[ids.length - 1];
  const before = {
    top: () => order.find((id) => !block.has(id)) ?? null,
    up: () => seen[seen.indexOf(ids[0]) - 1] ?? behind(ids[0]),
    down: () => behind(seen[seen.indexOf(last) + 1] ?? last),
    bottom: () => null,
  }[to]();
  const next = applyMove(order, ids, before);
  const step = to === "up" || to === "down";
  const look = (list: number[]) => (step ? list.filter((id) => shown.has(id) || block.has(id)) : list).join();
  return look(next) === look(order) ? null : { ids, before };
}

/**
 * Ziehen mit der Maus: Der Block landet vor Zeile `slot` der sichtbaren Liste (0 = ganz oben).
 * Null, wenn sich dadurch nichts Sichtbares ändert.
 */
export function planDrop(order: number[], visible: number[], wanted: number[], slot: number): Plan | null {
  const block = new Set(wanted);
  const ids = order.filter((id) => block.has(id));
  const place = new Map(order.map((id, i) => [id, i]));
  const free = (id: number) => place.has(id) && !block.has(id);
  const below = visible.slice(slot).find(free);
  const above = visible.slice(0, slot).findLast(free);
  if (!ids.length || (below === undefined && above === undefined)) return null;
  // Ganz unten: gleich hinter den letzten sichtbaren, Ausgeblendetes dahinter bleibt dahinter
  const before = below ?? order.slice(place.get(above!)! + 1).find((id) => !block.has(id)) ?? null;
  const shown = new Set(visible);
  const look = (list: number[]) => list.filter((id) => shown.has(id)).join();
  return look(applyMove(order, ids, before)) === look(order) ? null : { ids, before };
}

export const possibleMoves = (order: number[], visible: number[], ids: number[]): Move[] =>
  MOVES.filter((to) => planMove(order, visible, ids, to));

const KEYS: Record<string, Move> = { ArrowUp: "up", ArrowDown: "down", Home: "top", End: "bottom" };

/** Alt+Pfeil, Alt+Pos1, Alt+Ende */
export function moveKey(e: Pick<KeyboardEvent, "key" | "altKey" | "ctrlKey" | "shiftKey">): Move | null {
  return e.altKey && !e.ctrlKey && !e.shiftKey ? (KEYS[e.key] ?? null) : null;
}
