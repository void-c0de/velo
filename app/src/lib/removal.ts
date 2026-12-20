// Was vor dem Entfernen, Löschen und Neuladen gefragt wird.

import { tr, trn } from "./i18n.svelte";
import { bytes } from "./format";
import type { Item } from "./types";

type Entry = Pick<Item, "state" | "done" | "size" | "filename">;

export interface RemovalText {
  title: string;
  lines: string[];
  /** Fertige Dateien dabei: Papierkorb oder endgültig */
  trashable: boolean;
}

const started = (i: Pick<Entry, "state" | "done">) => i.state !== "done" && i.done > 0;

/**
 * Fertiges und Leeres verschwindet ohne Frage, bei Angefangenem gehen Daten verloren.
 * Laufendes zählt immer dazu: sein Stand kann einen Moment alt sein.
 */
export const needsConfirm = (items: Pick<Entry, "state" | "done">[]) => items.some((i) => i.state === "running" || started(i));

export const startedBytes = (items: Pick<Entry, "state" | "done">[]) =>
  items.reduce((sum, i) => sum + (started(i) ? i.done : 0), 0);

/** Rückfrage vor „Neu laden“ */
export function reloadText(items: Entry[]): Pick<RemovalText, "title" | "lines"> {
  const one = items.length === 1;
  const partial = startedBytes(items);
  const lines = one ? [items[0].filename] : [];
  if (partial) lines.push(tr("Bisher Geladenes ({size}) wird verworfen.", { size: bytes(partial) }));
  else if (items.some((i) => i.state === "running")) lines.push(tr(one ? "Der Download läuft gerade." : "Es laufen noch Downloads."));
  if (items.some((i) => i.state === "done")) lines.push(tr("Fertige Dateien bleiben, bis die neuen vollständig sind."));
  return { title: trn(items.length, "Von vorn laden?", "{n} Downloads von vorn laden?"), lines };
}

/** `files`: auch fertige Dateien löschen, nicht nur die Einträge. */
export function removalText(items: Entry[], files: boolean): RemovalText {
  const done = items.filter((i) => i.state === "done");
  const partial = startedBytes(items);
  const withData = done.length + items.filter(started).length;
  const one = items.length === 1;

  if (!files || withData === 0) {
    const lines = one ? [items[0].filename] : [];
    if (partial) lines.push(tr("Angefangenes ({size}) wird gelöscht.", { size: bytes(partial) }));
    else if (items.some((i) => i.state === "running")) lines.push(tr(one ? "Der Download läuft gerade." : "Es laufen noch Downloads."));
    else if (files) lines.push(tr("Es ist noch nichts geladen."));
    if (done.length) lines.push(tr(done.length === 1 && one ? "Die fertige Datei bleibt auf der Platte." : "Fertige Dateien bleiben auf der Platte."));
    return { title: trn(items.length, "Eintrag entfernen?", "{n} Einträge entfernen?"), lines, trashable: false };
  }

  const size = bytes(partial + done.reduce((sum, i) => sum + (i.size ?? i.done), 0));
  const lines = [one ? `${items[0].filename} (${size})` : tr("Zusammen {size}.", { size })];
  if (partial) lines.push(tr("Angefangenes wird sofort endgültig gelöscht."));
  const empty = items.length - withData;
  if (empty === 1) lines.push(tr("1 Eintrag ohne geladene Daten verschwindet nur aus der Liste."));
  else if (empty) lines.push(tr("{n} Einträge ohne geladene Daten verschwinden nur aus der Liste.", { n: empty }));
  return { title: trn(withData, "Datei löschen?", "{n} Dateien löschen?"), lines, trashable: done.length > 0 };
}
