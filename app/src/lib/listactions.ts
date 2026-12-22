// Was Aktionsleiste, Tastatur und Entpack-Angebot aus der Liste ableiten.

import { tr } from "./i18n.svelte";
import type { Item } from "./types";

export interface Tally {
  total: number;
  /** laufend oder wartend, auch auf einen frischen Link */
  pausable: number;
  /** pausiert oder fehlgeschlagen */
  resumable: number;
  done: number;
  unfinished: number;
}

type Stand = Pick<Item, "state"> & { error?: string | null };

/** Meldung aus dem Kern: Der Browser holt gerade einen frischen Link, danach geht es von selbst weiter. */
const WAITS_FOR_LINK = "Der Link ist abgelaufen. Velo wartet auf einen frischen aus dem Browser.";

export const pausable = (i: Stand): boolean =>
  i.state === "running" || i.state === "queued" || (i.state === "paused" && i.error === WAITS_FOR_LINK);
export const resumable = (i: Stand): boolean => i.state === "paused" || i.state === "failed";

export function tally(items: Stand[]): Tally {
  const t: Tally = { total: items.length, pausable: 0, resumable: 0, done: 0, unfinished: 0 };
  for (const i of items) {
    if (i.state === "done") t.done++;
    if (pausable(i)) t.pausable++;
    if (resumable(i)) t.resumable++;
  }
  t.unfinished = t.total - t.done;
  return t;
}

/** Rückfrage vor „Liste leeren“ */
export function clearText({ total, unfinished }: Pick<Tally, "total" | "unfinished">): string {
  if (total === 1) return tr(unfinished ? "1 Eintrag wird entfernt, er ist noch nicht fertig." : "1 Eintrag wird entfernt.");
  if (unfinished === total) return tr("{n} Einträge werden entfernt, alle noch nicht fertig.", { n: total });
  if (unfinished) return tr("{n} Einträge werden entfernt, davon {open} noch nicht fertig.", { n: total, open: unfinished });
  return tr("{n} Einträge werden entfernt.", { n: total });
}

/**
 * „Jetzt starten“: nicht während einer Wartezeit des Hosters, die gilt weiter. Steht ein Grund am
 * Eintrag, ist der Server nur ausgelastet, und ein Versuch von Hand geht jederzeit.
 */
export function canStartNow(item: Pick<Item, "state" | "retry_at" | "scheduled_at"> & { error?: string | null }, now = Date.now() / 1000): boolean {
  return item.state === "queued" && ((item.retry_at ?? 0) <= now || !!item.error);
}

/** Nächster Eintrag in Richtung `step`, an den Enden bleibt die Auswahl stehen. */
export function neighbor(ids: number[], selected: number | null, step: 1 | -1): number | null {
  if (!ids.length) return null;
  const i = selected === null ? -1 : ids.indexOf(selected);
  if (i < 0) return step > 0 ? ids[0] : ids[ids.length - 1];
  return ids[Math.min(ids.length - 1, Math.max(0, i + step))];
}

/** Welcher Eintrag nach dem Entfernen ausgewählt wird: der nächste übrige, am Ende der davor. */
export function survivor(ids: number[], selected: number | null, gone: Set<number>): number | null {
  const i = selected === null ? -1 : ids.indexOf(selected);
  if (i < 0) return null;
  const left = (id: number) => !gone.has(id);
  return ids.slice(i).find(left) ?? ids.slice(0, i).findLast(left) ?? null;
}

export const isArchive = (filename: string) => /\.(zip|7z|rar)$/i.test(filename);

interface Part {
  set: string;
  part: number;
  /** Name des Archivs ohne Teilnummer */
  name: string;
  /** Erst mit anderen Teilen mehrteilig: jede gewöhnliche .zip */
  alone: boolean;
}

/** Zu welchem mehrteiligen Archiv gehört der Name, und der wievielte Teil ist er? */
function partOf(filename: string): Part | null {
  // Läuft über die ganze Liste, das meiste ist kein Archiv
  if (!/\.(?:rar|zip|[r-tz]\d\d|\d{3})$/i.test(filename)) return null;
  const found = (name: string, part: number, set = name, alone = false): Part => ({ set: set.toLowerCase(), part, name, alone });
  let m = filename.match(/^(.+)\.part(\d+)(\.rar)$/i);
  if (m) return found(m[1] + m[3], +m[2], `${m[1]}.part.rar`);
  m = filename.match(/^(.+\.(?:7z|zip|rar))\.(\d{3})$/i);
  if (m) return found(m[1], +m[2], `${m[1]}.001`);
  // Alte Zählung: x.rar, x.r00 … x.r99, x.s00 …
  m = filename.match(/^(.+)\.(?:rar|([r-t])(\d\d))$/i);
  if (m) return found(m[2] ? `${m[1]}.rar` : filename, m[2] ? (m[2].toLowerCase().charCodeAt(0) - 114) * 100 + +m[3] + 2 : 1);
  // x.z01, x.z02 … x.zip. Die .zip ist eigentlich der letzte Teil, geöffnet wird aber sie.
  m = filename.match(/^(.+)\.(?:zip|z(\d\d))$/i);
  if (m) return m[2] ? found(`${m[1]}.zip`, +m[2] + 1) : found(filename, 1, filename, true);
  return null;
}

const folderOf = (path = "") => path.replace(/[\\/][^\\/]*$/, "").replaceAll("\\", "/").toLowerCase();

/** Archiv, zu dem der Eintrag gehört. Gleicher `key`: gleiches Archiv im selben Ordner. */
export function archiveKey(item: { filename: string; path?: string }): (Omit<Part, "set"> & { key: string }) | null {
  const p = partOf(item.filename);
  return p && { key: `${folderOf(item.path)}/${p.set}`, part: p.part, name: p.name, alone: p.alone };
}

/** Alle Teile desselben Archivs im selben Ordner, Teil 1 zuerst. Leer, wenn es kein Archivteil ist. */
export function archiveParts<T extends { filename: string; path?: string }>(item: T, items: T[]): T[] {
  const key = archiveKey(item)?.key;
  if (!key) return [];
  const parts = items.map((i) => ({ i, a: archiveKey(i) })).filter(({ a }) => a?.key === key);
  if (parts.every(({ a }) => a!.alone)) return [];
  return parts.sort((a, b) => a.a!.part - b.a!.part).map(({ i }) => i);
}

/** Knopf, der das ganze Archiv markiert. Ausgeblendete Teile kann er nicht mitnehmen. */
export function archivePick(shown: number, total: number): string | null {
  if (shown < 2) return null;
  return shown === total
    ? tr("Ganzes Archiv auswählen ({n} Teile)", { n: total })
    : tr("Sichtbare Teile auswählen ({shown} von {n})", { shown, n: total });
}

/**
 * Welches Archiv nach einem fertigen Download zum Entpacken anbieten? Bei mehrteiligen
 * erst, wenn alle Teile in der Liste fertig sind, und dann nur Teil 1.
 */
export function archiveToOffer<T extends Pick<Item, "state" | "filename"> & { path?: string }>(item: T, items: T[]): T | null {
  if (item.state !== "done") return null;
  const parts = archiveParts(item, items);
  if (!parts.length) return isArchive(item.filename) ? item : null;
  if (parts.some((i) => i.state !== "done")) return null;
  return partOf(parts[0].filename)?.part === 1 && isArchive(parts[0].filename) ? parts[0] : null;
}
