// Tasten im Hauptfenster: was eine Taste auslöst und auf welchen Eintrag sie wirkt.

import { moveKey, type Move } from "./order";

type Key = Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey">;

export interface Place {
  /** Dialog oder Menü offen */
  dialog: boolean;
  /** Fokus in einem Feld, das die Tasten selbst braucht */
  field: boolean;
  /** Fokus auf einem Knopf: Enter und Leertaste gehören ihm */
  button: boolean;
  /** Zeile im Fokus, die noch nicht ausgewählt ist (siehe `rowToPick`) */
  row: number | null;
  /** Anzahl der markierten Einträge */
  marked: number;
}

export type KeyAction =
  | "settings" | "add" | "search"
  | "remove" | "delete" | "copy" | "activate" | "folder" | "toggle" | "rename"
  /** nur die Zeile im Fokus auswählen */
  | "mark"
  /** vielleicht eine Taste der Auswahl, das entscheidet `dl.selectByKey` */
  | "select"
  | { move: Move }
  /** Paket auf- oder zuklappen */
  | { fold: "open" | "close" };

export function keyAction(e: Key, { dialog, field, button, row, marked }: Place): KeyAction | null {
  // Sonst löscht Entf hinter einem offenen Dialog den ausgewählten Download
  if (dialog) return null;
  const key = e.key.toLowerCase();
  if (e.ctrlKey && key === ",") return "settings";
  if (e.ctrlKey && key === "l") return "add";
  if (e.ctrlKey && !e.shiftKey && key === "f") return "search";
  if (field) return null;
  const move = moveKey(e);
  if (move) return { move };
  if (!marked && row === null) return "select";
  if ((key === "arrowright" || key === "arrowleft") && !e.ctrlKey && !e.shiftKey && !e.altKey) return { fold: key === "arrowright" ? "open" : "close" };
  if (key === "delete") return e.shiftKey ? "delete" : "remove";
  if (key === "f2" && !e.ctrlKey && !e.shiftKey && !e.altKey && (marked === 1 || row !== null)) return "rename";
  if (e.ctrlKey && !e.shiftKey && !e.altKey && key === "c") return "copy";
  if (button) return "select";
  if (key === "enter" && !e.shiftKey && !e.altKey) return e.ctrlKey ? "folder" : "activate";
  if (key === " ") return row === null ? "toggle" : "mark";
  return "select";
}

/**
 * Zeile, die vor der Aktion ausgewählt wird. Steht der sichtbare Rahmen (`framed`) auf einer
 * nicht (ganz) markierten Zeile, wirkt die Taste auf sie. Ein Mausklick auf einen Knopf zeigt keinen
 * Rahmen, dann gilt weiter die Auswahl. `self`: Fokus auf der Zeile selbst, nicht auf einem Knopf.
 */
export function rowToPick(focus: { id: number; self: boolean } | null, framed: number | null, marked: { has(id: number): boolean; size: number }): number | null {
  if (!focus || marked.has(focus.id)) return null;
  return focus.id === framed || (focus.self && !marked.size) ? focus.id : null;
}

/** Zeile, die Pfeil rechts und links meinen: die im Fokus, auch wenn sie schon markiert ist. Sonst die ausgewählte. */
export const rowToFold = (focus: { id: number; self: boolean } | null, framed: number | null, selected: number | null): number | null =>
  focus && (focus.self || focus.id === framed) ? focus.id : selected;
