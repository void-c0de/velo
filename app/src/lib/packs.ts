// Mehrteilige Archive als eine Zeile. Eine Paketzeile ist nur eine Ansicht: Markiert und
// verschoben werden immer die einzelnen Einträge. Einträge haben positive Nummern, Pakete negative.

import { bytes, eta, percent } from "./format";
import { tr, trn } from "./i18n.svelte";
import { archiveKey, pausable, resumable } from "./listactions";
import { finishedText, sortItems, type Sort, type Sortable } from "./listview";
import { MOVES, planDrop, planMove, type Move, type Plan } from "./order";
import type { DlState, Item } from "./types";

export interface PackInfo {
  /** Zeilennummer, negativ */
  id: number;
  /** Ordner und Archiv, bleibt über Neustarts gleich */
  key: string;
  /** Name ohne Teilnummer */
  name: string;
  /** Teile in der ganzen Liste, auch ausgeblendete */
  total: number;
}

/** Eintragsnummer -> Paket. Einzelne Dateien fehlen. */
export type PackIndex = ReadonlyMap<number, PackInfo>;

export interface Pack extends PackInfo {
  /** nur die sichtbaren Teile, in der Reihenfolge der Anzeige */
  parts: Item[];
}

export type Row =
  /** `child`: Teil eines aufgeklappten Pakets */
  | { id: number; pack: null; item: Item; child: boolean }
  | { id: number; pack: Pack; open: boolean };

/** Archive ab zwei Teilen. `idFor` vergibt die Zeilennummer. Liest nur Name und Ordner. */
export function indexPacks(items: Item[], idFor: (key: string) => number): PackIndex {
  const groups = new Map<string, { name: string; ids: number[]; alone: boolean }>();
  for (const item of items) {
    const a = archiveKey(item);
    if (!a) continue;
    const g = groups.get(a.key);
    if (!g) groups.set(a.key, { name: a.name, ids: [item.id], alone: a.alone });
    else {
      g.ids.push(item.id);
      g.alone &&= a.alone;
    }
  }
  const index = new Map<number, PackInfo>();
  for (const [key, { name, ids, alone }] of groups) {
    if (ids.length < 2 || alone) continue;
    const info: PackInfo = { id: idFor(key), key, name, total: ids.length };
    for (const id of ids) index.set(id, info);
  }
  return index;
}

const STATES: DlState[] = ["running", "queued", "failed", "paused"];

/** Läuft oder wartet noch etwas, zählt das. Fehler einzelner Teile nennt `packCounts`. */
export const packState = (parts: Pick<Item, "state">[]): DlState => STATES.find((s) => parts.some((i) => i.state === s)) ?? "done";

/** Steht beim Sortieren für das ganze Paket. Rechnet jeden Wert erst, wenn ihn jemand braucht, und nur einmal. */
function standIn(name: string, parts: Item[]): Sortable {
  const known = (values: (number | null | undefined)[]) => values.filter((v) => v != null);
  const extreme = (of: (...v: number[]) => number, values: (number | null | undefined)[]) => {
    const list = known(values);
    return list.length ? list.reduce((a, b) => of(a, b)) : null;
  };
  const compute = {
    id: () => extreme(Math.min, parts.map((i) => i.id))!,
    filename: () => name,
    state: () => packState(parts),
    size: () => {
      const sizes = known(parts.map((i) => i.size));
      return sizes.length ? sizes.reduce((a, b) => a + b) : null;
    },
    position: () => extreme(Math.min, parts.filter((i) => i.state !== "done").map((i) => i.position)),
    created_at: () => extreme(Math.max, parts.map((i) => i.created_at))!,
    finished_at: () => extreme(Math.max, parts.map((i) => i.finished_at)),
  };
  const row = {} as Sortable;
  for (const [key, get] of Object.entries(compute)) {
    Object.defineProperty(row, key, {
      configurable: true,
      get() {
        const value = get();
        Object.defineProperty(row, key, { value });
        return value;
      },
    });
  }
  return row;
}

/** Sortiert, die Teile eines Pakets stehen dabei immer hintereinander. */
export function arrange(items: Item[], sort: Sort, index: PackIndex): Item[] {
  if (!index.size) return sortItems(items, sort);
  const packs = new Map<PackInfo, Item[]>();
  const rows: Sortable[] = [];
  for (const item of items) {
    const info = index.get(item.id);
    const parts = info && packs.get(info);
    if (!info) rows.push(item);
    else if (parts) parts.push(item);
    else packs.set(info, [item]);
  }
  const inside = new Map<Sortable, Item[]>();
  for (const [info, parts] of packs) {
    const row = standIn(info.name, parts);
    inside.set(row, parts);
    rows.push(row);
  }
  return sortItems(rows, sort).flatMap((row) => {
    const parts = inside.get(row);
    return parts ? sortParts(parts, sort) : [row as Item];
  });
}

/** Nach Namen zählt die Teilnummer: „x.rar“ steht vor „x.r00“. */
function sortParts(parts: Item[], sort: Sort): Item[] {
  if (sort.key !== "name") return sortItems(parts, sort);
  const dir = sort.reverse ? -1 : 1;
  return parts
    .map((item) => ({ item, part: archiveKey(item)?.part ?? 0 }))
    .sort((a, b) => (a.part - b.part || a.item.id - b.item.id) * dir)
    .map(({ item }) => item);
}

/** Zeilen der Liste. `open`: Schlüssel der aufgeklappten Pakete */
export function toRows(visible: Item[], index: PackIndex, open: ReadonlySet<string>): Row[] {
  const groups = new Map<number, { pack: Pack | null; parts: Item[] }>();
  for (const item of visible) {
    const info = index.get(item.id);
    const id = info?.id ?? item.id;
    const known = groups.get(id);
    if (known) known.parts.push(item);
    else {
      const parts = [item];
      groups.set(id, { pack: info ? { ...info, parts } : null, parts });
    }
  }
  const rows: Row[] = [];
  for (const [id, { pack, parts }] of groups) {
    const isOpen = !!pack && open.has(pack.key);
    if (pack) rows.push({ id, pack, open: isOpen });
    if (!pack || isOpen) for (const item of parts) rows.push({ id: item.id, pack: null, item, child: !!pack });
  }
  return rows;
}

// ---- Stand eines Pakets ----
// Drei Teile, damit neue Bytes in der Zeile nicht auch die Zähler neu rechnen.

/** Zähler, ändern sich nur mit dem Zustand */
export function packCounts<T extends Pick<Item, "id" | "state"> & { error?: string | null }>(parts: T[], isMissing: (item: T) => boolean) {
  const n = (...states: DlState[]) => parts.filter((i) => states.includes(i.state)).length;
  return {
    count: parts.length,
    done: n("done"),
    failed: n("failed"),
    /** fertig, aber die Datei ist weg */
    missing: parts.filter(isMissing).length,
    pausable: parts.filter(pausable).length,
    resumable: parts.filter(resumable).length,
  };
}

/** Angehaltene Teile, deren Link abgelaufen ist. Die Meldung sagt, wie es weitergeht. */
export const needLink = <T extends Pick<Item, "state" | "error">>(parts: T[]): T[] => parts.filter((i) => i.state === "paused" && i.error);

export function packBytes(parts: Pick<Item, "state" | "size" | "done">[]) {
  let loaded = 0, size = 0, unknown = 0, sum = 0;
  let rest: number | null = 0;
  for (const i of parts) {
    const done = i.state === "done";
    const total = i.size ?? (done ? i.done : null);
    loaded += done ? total! : i.done;
    sum += done ? 100 : percent(i.done, total);
    if (total === null) unknown++;
    else size += total;
    if (i.state !== "running" && i.state !== "queued") continue;
    rest = rest === null || total === null ? null : rest + Math.max(0, total - i.done);
  }
  const all = parts.every((i) => i.state === "done");
  const pct = unknown ? sum / parts.length : percent(loaded, size);
  return {
    loaded,
    /** Summe der bekannten Größen */
    size,
    /** Teile ohne bekannte Größe */
    unknown,
    /** was noch lädt oder wartet, null ohne bekannte Größe */
    rest,
    /** 100 erst, wenn wirklich alles fertig ist */
    pct: all ? 100 : Math.min(99, pct),
  };
}

export const packSpeed = (parts: Pick<Item, "id" | "state">[], live: Record<number, { speed: number } | undefined>): number =>
  parts.reduce((sum, i) => sum + (i.state === "running" ? (live[i.id]?.speed ?? 0) : 0), 0);

/** Wartender Teil, der als Nächstes startet, sonst der erste, der auf etwas anderes wartet */
export function firstWaiting(parts: Item[], places: ReadonlyMap<number, number>): Item | null {
  const place = (i: Item) => places.get(i.id) ?? Infinity;
  const queued = parts.filter((i) => i.state === "queued");
  return queued.length ? queued.reduce((a, b) => (place(b) < place(a) ? b : a)) : null;
}

type Bytes = ReturnType<typeof packBytes>;

/** „1 GB von 20 GB“, mit unbekannten Größen „1 GB von mind. 5 GB“ */
export function loadedText({ loaded, size, unknown }: Pick<Bytes, "loaded" | "size" | "unknown">): string {
  return tr("{done} von {size}", { done: bytes(loaded), size: !unknown ? bytes(size) : size ? tr("mind. {size}", { size: bytes(size) }) : "–" });
}

/** Zweite Zeile eines Pakets. Alle Zahlen gelten für die sichtbaren Teile, `total` sind alle. */
export function packText(
  state: DlState,
  { count, done, missing }: Pick<ReturnType<typeof packCounts>, "count" | "done" | "missing">,
  size: Bytes,
  { total, speed, waiting, hint, finished, clock }: { total: number; speed: number; waiting: string; hint?: string; finished: (number | null | undefined)[]; clock: number },
): string {
  const hidden = count < total;
  const ready = tr("{done} von {n} fertig", { done, n: count });
  const text = (): string[] => {
    switch (state) {
      case "running": {
        const rest = size.rest ? eta(size.rest, speed) : "";
        return [ready, loadedText(size), rest && tr("noch {rest}", { rest })];
      }
      case "queued": return [ready, waiting];
      case "paused": return hint ? [ready, hint] : [tr("Pausiert"), ready, loadedText(size)];
      case "failed": return [ready, loadedText(size)];
      case "done": {
        if (missing) return [trn(missing, "{n} Datei nicht mehr da", "{n} Dateien nicht mehr da")];
        const at = finished.reduce<number>((a, b) => Math.max(a, b ?? 0), 0);
        return [hidden ? "" : trn(count, "{n} Teil", "{n} Teile"), bytes(size.size), at ? finishedText(at, clock) : ""];
      }
    }
  };
  return [hidden ? tr("{shown} von {n} Teilen sichtbar", { shown: count, n: total }) : "", ...text()].filter(Boolean).join(" · ");
}

// ---- Warteschlange ----

/**
 * Warteschlange, in der ein Schritt an ganzen Paketen vorbeigeht. Wandern nur einzelne Teile
 * eines Pakets, bleiben sie darin: Dann zählen nur dessen Teile, und `end` ist der erste Eintrag
 * dahinter. Sonst steht für jedes Paket nur sein vorderster Teil, dort zeigt es die Liste auch an.
 */
function reduce(order: number[], wanted: number[], packs: number[][]): { list: number[]; end: number | null; within: boolean } {
  const block = new Set(wanted);
  const moving = order.filter((id) => block.has(id));
  const queued = new Set(order);
  const parts = new Set(packs.find((p) => p.includes(moving[0])));
  if (moving.every((id) => parts.has(id)) && [...parts].some((id) => queued.has(id) && !block.has(id))) {
    const last = order.findLastIndex((id) => parts.has(id));
    return { list: order.filter((id) => parts.has(id)), end: order[last + 1] ?? null, within: true };
  }
  const packOf = new Map(packs.flatMap((p) => p.map((id) => [id, p] as const)));
  // Wandert nur ein Teil des Pakets mit, steht es zweimal da: einmal für die, die bleiben
  const seen = { moves: new Set<number[]>(), stays: new Set<number[]>() };
  const list = order.filter((id) => {
    const pack = packOf.get(id);
    if (!pack) return true;
    const known = seen[block.has(id) ? "moves" : "stays"];
    return !known.has(pack) && !!known.add(pack);
  });
  return { list, end: null, within: false };
}

/** Aus dem Plan für die gekürzte Warteschlange der für alle, die wandern */
function whole(plan: Plan | null, order: number[], wanted: number[], end: number | null): Plan | null {
  const block = new Set(wanted);
  return plan && { ids: order.filter((id) => block.has(id)), before: plan.before ?? end };
}

/**
 * Wartende Teile ladender Pakete. Das Paket steht oben, egal welchen Platz sie haben: Für andere
 * Zeilen sind sie deshalb kein Nachbar.
 */
export const loadingParts = (packs: Pick<Item, "id" | "state">[][]): Set<number> =>
  new Set(packs.filter((p) => packState(p) === "running").flatMap((p) => p.map((i) => i.id)));

/** Wie `planMove`, aber Pakete bleiben zusammen. `packs`: sichtbare Teile je Paket, `loading`: siehe `loadingParts` */
export function planRows(order: number[], visible: Iterable<number>, wanted: number[], to: Move, packs: number[][], loading: ReadonlySet<number> = new Set()): Plan | null {
  const { list, end, within } = reduce(order, wanted, packs);
  const shown = within ? visible : [...visible].filter((id) => !loading.has(id));
  return whole(planMove(list, shown, wanted, to), order, wanted, end);
}

/** Schritte, die etwas ändern */
export const possibleMoves = (order: number[], visible: number[], wanted: number[], packs: number[][], loading?: ReadonlySet<number>): Move[] =>
  MOVES.filter((to) => planRows(order, visible, wanted, to, packs, loading));

/**
 * Ziehen: Woran sich jede Zeile beim Loslassen orientiert (`anchors`), für `dropZone` mit der
 * Warteschlange `list` und für `snapSlot`. Alle Zeilen eines Pakets haben denselben Anker, mitten
 * hinein geht es nur mit seinen eigenen Teilen. Kommt nichts mehr dahinter, gilt `end`. Ein
 * ladendes Paket ist wie jede ladende Zeile kein Ziel.
 */
export function dropRows(rows: Row[], order: number[], wanted: number[]): { anchors: number[]; list: number[]; end: number | null } {
  const packs = rows.flatMap((r) => (r.pack ? [{ id: r.id, parts: r.pack.parts.map((i) => i.id), loading: packState(r.pack.parts) === "running" }] : []));
  const { list, end, within } = reduce(order, wanted, packs.map((p) => p.parts));
  if (within) return { anchors: rows.map((r) => r.id), list, end };
  const block = new Set(wanted);
  const place = new Map(list.map((id, i) => [id, i]));
  const anchor = new Map<number, number>();
  for (const { id, parts, loading } of packs) {
    const queued = parts.filter((p) => place.has(p)).sort((a, b) => place.get(a)! - place.get(b)!);
    const stays = queued.find((p) => !block.has(p));
    const at = (loading && stays !== undefined ? id : stays ?? queued[0]) ?? id;
    for (const row of [id, ...parts]) anchor.set(row, at);
  }
  return { anchors: rows.map((r) => anchor.get(r.id) ?? r.id), list, end };
}

/** Lücke mitten in einem Paket: zu dessen näherer Kante */
export function snapSlot(slot: number, anchors: number[]): number {
  if (slot <= 0 || slot >= anchors.length || anchors[slot - 1] !== anchors[slot]) return slot;
  let from = slot, to = slot;
  while (from > 0 && anchors[from - 1] === anchors[slot]) from--;
  while (to < anchors.length && anchors[to] === anchors[slot]) to++;
  return slot - from < to - slot ? from : to;
}

/** Loslassen vor Zeile `slot`. Null, wenn sich nichts Sichtbares ändert. */
export function planRowDrop(rows: Row[], order: number[], wanted: number[], slot: number): Plan | null {
  const { anchors, list, end } = dropRows(rows, order, wanted);
  return whole(planDrop(list, anchors, wanted, snapSlot(slot, anchors)), order, wanted, end);
}

// ---- Gespeicherte Wahl ----

/** `on`: Archive zusammenfassen, ohne gespeicherte Wahl an. `open`: Schlüssel der aufgeklappten. */
export function parsePacks(raw: string | null): { on: boolean; open: string[] } {
  try {
    const { on, open } = JSON.parse(raw ?? "") as { on?: unknown; open?: unknown };
    return {
      on: typeof on === "boolean" ? on : true,
      open: Array.isArray(open) ? open.filter((k) => typeof k === "string") : [],
    };
  } catch {
    return { on: true, open: [] };
  }
}
