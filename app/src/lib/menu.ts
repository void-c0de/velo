// Was das Kontextmenü anbietet. Unpassendes fehlt, statt ausgegraut zu sein.

import { tr } from "./i18n.svelte";
import { canStartNow, isArchive, tally } from "./listactions";
import type { Move } from "./order";
import { needsConfirm } from "./removal";
import type { Item } from "./types";

export type Action =
  | "open" | "folder" | "extract" | "start" | "pause" | "resume" | "reload" | Move | "archive" | "relocate" | "rename" | "stopmove"
  | "fold" | "copy" | "remove" | "delete" | "all" | "downloads";

export interface Entry {
  id: Action;
  label: string;
  /** Taste mit derselben Wirkung */
  keys?: string;
}

export interface MenuContext {
  /** Schritte, die etwas ändern */
  moves: Move[];
  /** Text für „Ganzes Archiv auswählen“, null ohne weitere Teile */
  archive: string | null;
  /** Starten oder Pausieren ist schon unterwegs */
  busy: boolean;
  /** gestartet, aber noch nicht am Laden */
  starting: boolean;
  /** Dateien ziehen gerade um oder warten darauf */
  moving: boolean;
  /** Alle Dateien sind verschwunden */
  missing: boolean;
  /** Genau ein Paket ist gewählt. `ready`: alle Teile da, lässt sich entpacken */
  pack?: { open: boolean; ready: boolean } | null;
}

const MOVE_ENTRY: Record<Move, Entry> = {
  top: { id: "top", label: "Ganz nach oben", keys: "Alt+Pos1" },
  up: { id: "up", label: "Nach oben", keys: "Alt+↑" },
  down: { id: "down", label: "Nach unten", keys: "Alt+↓" },
  bottom: { id: "bottom", label: "Ganz nach unten", keys: "Alt+Ende" },
};

/** Gruppen von Einträgen, dazwischen steht eine Linie. */
export function menuFor(items: Item[], { moves, archive, busy, starting, moving, missing, pack = null }: MenuContext): Entry[][] {
  // Ein Paket bleibt ein Paket, auch wenn gerade nur ein Teil zu sehen ist
  const one = items.length === 1 && !pack ? items[0] : null;
  const single = items.length === 1;
  const t = tally(items);
  const move = (m: Move): Entry => ({ id: m, label: tr(MOVE_ENTRY[m].label), keys: tr(MOVE_ENTRY[m].keys!) });
  const failedOnly = items.every((i) => i.state === "done" || i.state === "failed");
  const groups: (Entry | false | null)[][] = [
    [
      one?.state === "done" && !missing && { id: "open", label: tr("Öffnen"), keys: "Enter" },
      pack && { id: "fold", label: pack.open ? tr("Zuklappen") : tr("Aufklappen"), keys: pack.open ? "←" : "→" },
      (one || pack) && { id: "folder", label: tr("Im Ordner zeigen"), keys: tr("Strg+Enter") },
      (pack ? pack.ready : one?.state === "done" && !missing && isArchive(one.filename)) && { id: "extract", label: tr("Entpacken …") },
    ],
    busy
      ? []
      : [
          one && canStartNow(one) && !starting && { id: "start", label: tr("Jetzt starten") },
          t.pausable > 0 && { id: "pause", label: tr("Pausieren"), keys: tr("Leertaste") },
          t.resumable > 0 && { id: "resume", label: tr(failedOnly ? "Erneut versuchen" : "Fortsetzen"), keys: t.pausable ? undefined : tr("Leertaste") },
          { id: "reload", label: tr(needsConfirm(items) ? "Neu laden …" : "Neu laden") },
        ],
    moving
      ? [{ id: "stopmove", label: tr("Verschieben abbrechen") }]
      : [
          !missing && { id: "relocate", label: tr("Verschieben nach …") },
          one && !missing && { id: "rename", label: tr("Umbenennen …"), keys: "F2" },
        ],
    [...moves.map(move), archive !== null && { id: "archive", label: archive }],
    [
      { id: "copy", label: single ? tr("Link kopieren") : tr("{n} Links kopieren", { n: items.length }), keys: tr("Strg+C") },
      { id: "remove", label: tr("Aus Liste entfernen"), keys: tr("Entf") },
      items.some((i) => i.state === "done" || i.done > 0) && { id: "delete", label: tr(single ? "Datei löschen …" : "Dateien löschen …"), keys: tr("Umschalt+Entf") },
    ],
  ];
  return groups.map((g) => g.filter((e) => !!e)).filter((g) => g.length);
}

/** Menü auf der leeren Fläche der Liste */
export function emptyMenu(visible: number): Entry[][] {
  const folder: Entry = { id: "downloads", label: tr("Download-Ordner öffnen") };
  return [visible ? [{ id: "all", label: tr("Alles auswählen"), keys: tr("Strg+A") }, folder] : [folder]];
}

const EDGE = 8;

/** Am Zeiger, am Fensterrand nach links oder oben umgeklappt, immer ganz im Fenster. */
export function menuPosition(at: { x: number; y: number }, size: { w: number; h: number }, view: { w: number; h: number }) {
  const fit = (p: number, len: number, max: number) => {
    const flipped = p + len > max - EDGE && p - len >= EDGE ? p - len : p;
    return Math.max(EDGE, Math.min(flipped, max - len - EDGE));
  };
  return { x: fit(at.x, size.w, view.w), y: fit(at.y, size.h, view.h) };
}
