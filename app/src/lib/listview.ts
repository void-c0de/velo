// Was die Liste zeigt und in welcher Reihenfolge. Ändert nie, was als Nächstes startet.

import { explain } from "./errors";
import { i18n, tr } from "./i18n.svelte";
import type { DlState, Item } from "./types";

// ---- Suche ----

const fold = (s: string) => s.normalize("NFC").toLowerCase();

export const searchWords = (query: string): string[] => fold(query).split(/\s+/).filter(Boolean);

/** Jedes Wort muss in Name, Adresse, Ordner oder Paketname vorkommen, die Reihenfolge ist egal. */
export function matchesWords(item: Pick<Item, "filename" | "url" | "path">, words: string[], pack = ""): boolean {
  if (!words.length) return true;
  const text = fold(`${item.filename}\n${item.url}\n${item.path}\n${pack}`);
  return words.every((w) => text.includes(w));
}

// ---- Sortierung ----

export const SORTS = [
  { key: "queue", label: "Warteschlange" },
  { key: "added", label: "Hinzugefügt" },
  { key: "name", label: "Name" },
  { key: "size", label: "Größe" },
  { key: "state", label: "Status" },
  { key: "finished", label: "Fertig seit" },
] as const;

export type SortKey = (typeof SORTS)[number]["key"];

export interface Sort {
  key: SortKey;
  reverse: boolean;
}

/** Was das Sortieren liest */
export type Sortable = Pick<Item, "id" | "filename" | "size" | "state" | "position" | "created_at" | "finished_at">;

type Compare = (a: Sortable, b: Sortable) => number;

const names = new Intl.Collator("de", { numeric: true });
const STATE_ORDER: Record<DlState, number> = { running: 0, queued: 1, paused: 2, failed: 3, done: 4 };
const finishedAt = (i: Sortable) => (i.state === "done" ? i.finished_at : null);

/** Einträge ohne Platz (älterer Kern) stehen hinter denen mit Platz. */
export const byPlace = (a: Pick<Item, "id" | "position">, b: Pick<Item, "id" | "position">): number => {
  if (a.position == null || b.position == null) return +(a.position == null) - +(b.position == null) || a.id - b.id;
  return a.position - b.position || a.id - b.id;
};

/** Laufende oben, dann Unfertige nach Platz, dann Fertige (zuletzt fertig zuerst) */
const byQueue: Compare = (a, b) => {
  const group = (i: Sortable) => (i.state === "running" ? 0 : i.state === "done" ? 2 : 1);
  if (group(a) !== group(b)) return group(a) - group(b);
  return a.state === "done" ? (b.finished_at ?? -1) - (a.finished_at ?? -1) || b.id - a.id : byPlace(a, b);
};

/** Größter Wert zuerst. Fehlt er, steht der Eintrag unten, egal wie herum sortiert wird. */
const byValue = (value: (i: Sortable) => number | null | undefined, dir: number): Compare => (a, b) => {
  const x = value(a), y = value(b);
  if (x == null || y == null) return +(x == null) - +(y == null);
  return (y - x) * dir;
};

export function sortItems<T extends Sortable>(items: T[], { key, reverse }: Sort): T[] {
  const dir = reverse ? -1 : 1;
  const main: Record<SortKey, Compare> = {
    queue: byQueue,
    added: (a, b) => (b.created_at - a.created_at || b.id - a.id) * dir,
    name: (a, b) => names.compare(a.filename, b.filename) * dir,
    size: byValue((i) => i.size, dir),
    state: (a, b) => (STATE_ORDER[a.state] - STATE_ORDER[b.state]) * dir,
    // Fertige ohne Zeitpunkt stehen noch vor den Unfertigen
    finished: (a, b) => byValue(finishedAt, dir)(a, b) || +(b.state === "done") - +(a.state === "done"),
  };
  return [...items].sort((a, b) => main[key](a, b) || byQueue(a, b));
}

/** Dieselbe nochmal dreht die Richtung. Die Warteschlange hat nur eine. */
export const nextSort = (now: Sort, key: SortKey): Sort => ({ key, reverse: key !== "queue" && key === now.key && !now.reverse });

export function parseSort(raw: string | null): Sort {
  try {
    const { key, reverse } = JSON.parse(raw ?? "") as Sort;
    if (SORTS.some((s) => s.key === key)) return { key, reverse: key !== "queue" && reverse === true };
  } catch {
    // unlesbar: Standard
  }
  return { key: "queue", reverse: false };
}

// ---- Warteschlange ----

/** Termin oder Hoster-Wartezeit, die noch läuft */
function deadline(item: Pick<Item, "retry_at" | "scheduled_at">, now: number): number | null {
  const at = Math.max(item.retry_at ?? 0, item.scheduled_at ?? 0);
  return at > now ? at : null;
}

/** Platz jedes startbereiten Eintrags. Wer auf eine Uhrzeit wartet, zählt nicht mit. */
export function queuePlaces(items: Item[], now: number): Map<number, number> {
  const ready = items.filter((i) => i.state === "queued" && deadline(i, now) === null).sort(byPlace);
  return new Map(ready.map((i, n) => [i.id, n + 1]));
}

const MAX_DATE = 253402300799;

/** Worauf ein wartender Eintrag wartet. `blocked`: Name der fehlenden Schnittstelle. */
export function waitingText(
  item: Pick<Item, "retry_at" | "scheduled_at" | "error">,
  { place, blocked, now }: { place: number | undefined; blocked: string | null; now: number },
): string {
  const at = deadline(item, now);
  if (at !== null && at <= MAX_DATE) {
    // Der Kern nennt einen Grund: Dann ist der Server nur ausgelastet
    if (at === item.retry_at && item.error) return explain(item.error);
    const time = new Date(at * 1000).toLocaleString(i18n.locale);
    return tr(at === item.retry_at ? "Hoster-Wartezeit bis {time}" : "Start geplant für {time}", { time });
  }
  if (blocked) return tr("Wartet auf „{name}“", { name: blocked });
  if (item.error) return explain(item.error);
  return place ? tr("Wartet · Platz {place}", { place }) : tr("Wartet …");
}

/** „heute 14:32“, „gestern 23:59“, „05.03. 09:05“, „20.12.2025“ */
export function finishedText(at: number, now: number): string {
  const then = new Date(at * 1000);
  const today = new Date(now * 1000);
  const yesterday = new Date(today.getFullYear(), today.getMonth(), today.getDate() - 1);
  const time = then.toLocaleTimeString(i18n.locale, { hour: "2-digit", minute: "2-digit" });
  if (then.toDateString() === today.toDateString()) return tr("heute {time}", { time });
  if (then.toDateString() === yesterday.toDateString()) return tr("gestern {time}", { time });
  if (then.getFullYear() !== today.getFullYear()) return then.toLocaleDateString(i18n.locale, { day: "2-digit", month: "2-digit", year: "numeric" });
  return `${then.toLocaleDateString(i18n.locale, { day: "2-digit", month: "2-digit" })} ${time}`;
}
