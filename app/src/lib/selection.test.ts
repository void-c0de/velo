import { describe, expect, it } from "vitest";
import { byClick, byKey, markOnly, NONE, pick, selectedText, summarize, trim, type Selection } from "./selection";
import type { DlState } from "./types";

const order = [10, 20, 30, 40, 50];
const sel = (current: number | null, marked: number[], anchor = current): Selection => ({ current, anchor, marked: new Set(marked) });
/** aktuelle Zeile und Markierte, in der Reihenfolge der Liste */
const show = (s: Selection | null) => s && [s.current, [...s.marked].sort((a, b) => a - b)];
const plain = {}, ctrl = { ctrlKey: true }, shift = { shiftKey: true };
const key = (k: string, mods: object = {}) => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, ...mods });

describe("Klick", () => {
  it("wählt genau einen, nochmal klicken lässt ihn ausgewählt", () => {
    const one = byClick(sel(10, [10, 20]), 30, order, plain);
    expect(show(one)).toEqual([30, [30]]);
    expect(show(byClick(one, 30, order, plain))).toEqual([30, [30]]);
    // aus einer Auswahl heraus bleibt nur der angeklickte
    expect(show(byClick(sel(10, [10, 30]), 30, order, plain))).toEqual([30, [30]]);
  });

  it("mit Strg kommt einer dazu oder fällt weg", () => {
    const two = byClick(pick(20), 40, order, ctrl);
    expect(show(two)).toEqual([40, [20, 40]]);
    expect(show(byClick(two, 20, order, ctrl))).toEqual([40, [40]]);
    // fällt die aktuelle Zeile weg, übernimmt die nächste markierte, am Ende die davor
    expect(show(byClick(sel(30, [10, 30, 50]), 30, order, ctrl))).toEqual([50, [10, 50]]);
    expect(show(byClick(sel(50, [10, 30, 50]), 50, order, ctrl))).toEqual([30, [10, 30]]);
    expect(show(byClick(pick(20), 20, order, ctrl))).toEqual([null, []]);
    expect(show(byClick(NONE, 20, order, ctrl))).toEqual([20, [20]]);
  });

  it("mit Umschalt markiert er den Bereich, der Anfang bleibt stehen", () => {
    const down = byClick(pick(20), 40, order, shift);
    expect(show(down)).toEqual([40, [20, 30, 40]]);
    expect(show(byClick(down, 10, order, shift))).toEqual([10, [10, 20]]);
    expect(show(byClick(NONE, 30, order, shift))).toEqual([30, [30]]);
    // Anfang nicht mehr zu sehen: ab der aktuellen Zeile
    expect(show(byClick(sel(30, [30], 99), 40, order, shift))).toEqual([40, [30, 40]]);
  });

  it("mit Strg und Umschalt kommt der Bereich dazu", () => {
    const s = byClick(byClick(pick(10), 30, order, ctrl), 50, order, { ctrlKey: true, shiftKey: true });
    expect(show(s)).toEqual([50, [10, 30, 40, 50]]);
  });
});

describe("Tasten", () => {
  it("Pfeile wählen den nächsten, an den Enden bleibt er stehen", () => {
    expect(show(byKey(sel(20, [20, 30]), order, key("ArrowDown")))).toEqual([30, [30]]);
    expect(show(byKey(pick(20), order, key("ArrowUp")))).toEqual([10, [10]]);
    expect(show(byKey(pick(50), order, key("ArrowDown")))).toEqual([50, [50]]);
    expect(show(byKey(NONE, order, key("ArrowDown")))).toEqual([10, [10]]);
    expect(show(byKey(NONE, order, key("ArrowUp")))).toEqual([50, [50]]);
    expect(show(byKey(NONE, [], key("ArrowDown")))).toEqual([null, []]);
  });

  it("Umschalt+Pfeil erweitert und verkleinert wieder", () => {
    let s = byKey(pick(30), order, key("ArrowDown", shift))!;
    s = byKey(s, order, key("ArrowDown", shift))!;
    expect(show(s)).toEqual([50, [30, 40, 50]]);
    s = byKey(s, order, key("ArrowUp", shift))!;
    expect(show(s)).toEqual([40, [30, 40]]);
    s = byKey(byKey(s, order, key("ArrowUp", shift))!, order, key("ArrowUp", shift))!;
    expect(show(s)).toEqual([20, [20, 30]]);
    expect(show(byKey(NONE, order, key("ArrowDown", shift)))).toEqual([10, [10]]);
    expect(show(byKey(NONE, [], key("ArrowDown", shift)))).toEqual([null, []]);
  });

  it("Strg+A markiert alles Sichtbare, die aktuelle Zeile bleibt", () => {
    expect(show(byKey(pick(30), order, key("a", ctrl)))).toEqual([30, order]);
    expect(show(byKey(NONE, order, key("A", ctrl)))).toEqual([10, order]);
    expect(show(byKey(NONE, [], key("a", ctrl)))).toEqual([null, []]);
  });

  it("Esc hebt auf", () => {
    expect(show(byKey(sel(20, [20, 30]), order, key("Escape")))).toEqual([null, []]);
  });

  it("andere Tasten gehören nicht zur Auswahl", () => {
    for (const e of [key("a"), key("b", ctrl), key("a", { ctrlKey: true, altKey: true }), key("ArrowDown", { altKey: true }), key("Enter"), key("Delete")]) {
      expect(byKey(pick(20), order, e)).toBeNull();
    }
  });
});

describe("trim kürzt auf das, was zu sehen ist", () => {
  it("Filterwechsel: nur Sichtbares bleibt markiert", () => {
    expect(show(trim(sel(20, [10, 20, 40]), order, [10, 20, 50]))).toEqual([20, [10, 20]]);
    expect(show(trim(sel(20, [10, 20]), order, [30]))).toEqual([null, []]);
    expect(show(trim(pick(20), order, []))).toEqual([null, []]);
  });
  it("verschwindet die aktuelle Zeile, übernimmt die nächste markierte", () => {
    expect(show(trim(sel(30, [10, 30, 40]), order, [10, 40, 50]))).toEqual([40, [10, 40]]);
    expect(show(trim(sel(50, [10, 30, 50]), order, [10, 30]))).toEqual([30, [10, 30]]);
    // alte Reihenfolge unbekannt
    expect(show(trim(sel(50, [10, 30, 50]), [], [10, 30]))).toEqual([10, [10, 30]]);
  });
  it("der Anfang eines Bereichs wandert mit, wenn er verschwindet", () => {
    const s = trim(sel(40, [20, 30, 40], 20), order, [10, 30, 40, 50]);
    expect(show(byClick(s, 50, [10, 30, 40, 50], shift))).toEqual([50, [40, 50]]);
  });
  it("umsortiert oder unverändert: dieselbe Auswahl", () => {
    const s = sel(20, [20, 30]);
    expect(trim(s, order, [50, 30, 20])).toBe(s);
    expect(trim(NONE, order, [])).toBe(NONE);
  });
});

describe("markOnly", () => {
  it("markiert genau diese, die aktuelle Zeile bleibt, wenn sie dabei ist", () => {
    expect(show(markOnly(pick(30), [20, 30, 40]))).toEqual([30, [20, 30, 40]]);
    expect(show(markOnly(pick(10), [20, 30]))).toEqual([20, [20, 30]]);
    expect(show(markOnly(pick(10), []))).toEqual([null, []]);
  });
});

describe("Zusammenfassung", () => {
  const GB = 1024 ** 3;
  const row = (state: DlState, size: number | null, done = 0) => ({ state, size, done });

  it("zählt Größe und Zustände", () => {
    expect(summarize([row("done", GB, GB), row("queued", 2 * GB), row("queued", null), row("running", null, 5)])).toEqual({
      count: 4, size: 3 * GB + 5, unknown: 2, states: [["running", 1], ["queued", 2], ["done", 1]],
    });
  });
  it("Text für die Aktionsleiste", () => {
    expect(selectedText(summarize([row("done", GB), row("queued", 2 * GB)]))).toEqual(["2 ausgewählt", "3,00 GB"]);
    expect(selectedText(summarize([row("done", GB), row("queued", null)]))).toEqual(["2 ausgewählt", "mind. 1,00 GB"]);
    expect(selectedText(summarize([row("queued", null), row("queued", null)]))).toEqual(["2 ausgewählt", "Größe unbekannt"]);
    // fertig ohne Größenangabe des Servers: geladen ist die Größe
    expect(selectedText(summarize([row("done", null, GB), row("done", GB)]))).toEqual(["2 ausgewählt", "2,00 GB"]);
  });
});
