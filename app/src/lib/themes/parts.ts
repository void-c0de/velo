// Welches Element gehört zu welchem Baustein? Ein neues Teil bekommt hier eine Zeile.

import type { Block } from "./blocks";

export interface Part {
  block: Block;
  /** Name am Rahmen, deutscher Schlüssel für tr() */
  label: string;
  selector: string;
}

/** Was partOf von einem Element braucht */
export interface Node {
  parentElement: Node | null;
  matches(selector: string): boolean;
}

/** Passen mehrere Zeilen auf dasselbe Element, gilt die erste */
export const PARTS: Part[] = [
  { block: "primary", label: "Hauptknopf", selector: ".go, .btn.primary" },
  { block: "controls", label: "Fensterknöpfe", selector: ".controls" },
  { block: "tool", label: "Symbolknopf", selector: ".icon-btn, .row > .fold" },
  { block: "button", label: "Knopf", selector: ".btn, .mini, .actionbar > button, .sort > .toggle" },
  { block: "toggle", label: "Schalter", selector: 'input[type="checkbox"], input[type="range"], label.check' },
  { block: "graph", label: "Tempo-Kurve", selector: ".graph" },
  { block: "field", label: "Eingabefeld", selector: ".add, .search, .meter, select" },
  { block: "bar", label: "Fortschrittsbalken", selector: ".bar" },
  { block: "fileicon", label: "Dateisymbol", selector: ".fi" },
  { block: "row", label: "Zeile", selector: ".row" },
  { block: "nav", label: "Seitenleiste", selector: "nav" },
  { block: "popup", label: "Menü oder Hinweis", selector: '.menu, .toast, [role="dialog"]' },
];

export const SCENE: Part = { block: "scene", label: "Hintergrund", selector: "" };

/** Hier wirkt der Modus nicht */
export const IGNORE = "[data-pick-ignore]";

/** Innerstes Teil um ein Element herum, sonst der Hintergrund. null: gehört zur Leiste. */
export function partOf<T extends Node>(start: T): { part: Part; el: T } | null {
  let found: { part: Part; el: T } | null = null;
  let last = start;
  for (let el: T | null = start; el; el = el.parentElement as T | null) {
    if (el.matches(IGNORE)) return null;
    const part: Part | undefined = found ? undefined : PARTS.find((p) => el!.matches(p.selector));
    if (part) found = { part, el };
    last = el;
  }
  return found ?? { part: SCENE, el: last };
}
