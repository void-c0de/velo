import { describe, expect, it } from "vitest";
import { byClick, byKey, markOnly, markState, NONE, pick, selectedText, summarize, trim, type Selection } from "./selection";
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

describe("Pakete", () => {
  /** Paket -1 mit 21, 22, 23 und Paket -2 mit 41, 42 */
  const packs: Record<number, number[]> = { [-1]: [21, 22, 23], [-2]: [41, 42] };
  const parts = (row: number) => (row < 0 ? (packs[row] ?? []) : [row]);
  const shut = [10, -1, 30, -2, 50];
  const open = [10, -1, 21, 22, 23, 30, -2, 50];

  it("Klick markiert alle Teile, Strg nimmt sie zusammen dazu und weg", () => {
    const one = byClick(pick(10), -1, shut, plain, parts);
    expect(show(one)).toEqual([-1, [21, 22, 23]]);
    const two = byClick(one, -2, shut, ctrl, parts);
    expect(show(two)).toEqual([-2, [21, 22, 23, 41, 42]]);
    expect(show(byClick(two, -2, shut, ctrl, parts))).toEqual([-1, [21, 22, 23]]);
    expect(byClick(one, -1, shut, ctrl, parts)).toBe(NONE);
  });

  it("Strg auf den Kopf eines halb markierten Pakets markiert den Rest", () => {
    expect(show(byClick(pick(22), -1, open, ctrl, parts))).toEqual([-1, [21, 22, 23]]);
  });

  it("Strg auf einen Teil eines ganz markierten Pakets nimmt nur ihn weg", () => {
    expect(show(byClick(pick(-1, parts), 22, open, ctrl, parts))).toEqual([-1, [21, 23]]);
  });

  it("Umschalt nimmt Pakete ganz mit", () => {
    expect(show(byClick(pick(10), 30, shut, shift, parts))).toEqual([30, [10, 21, 22, 23, 30]]);
    expect(show(byClick(pick(22), 30, open, shift, parts))).toEqual([30, [22, 23, 30]]);
  });

  it("Pfeile gehen von Zeile zu Zeile, Strg+A nimmt alles", () => {
    expect(show(byKey(pick(10), shut, key("ArrowDown"), parts))).toEqual([-1, [21, 22, 23]]);
    expect(show(byKey(pick(-1, parts), open, key("ArrowDown"), parts))).toEqual([21, [21]]);
    expect(show(byKey(pick(-1, parts), shut, key("ArrowDown", shift), parts))).toEqual([30, [21, 22, 23, 30]]);
    expect(show(byKey(NONE, shut, key("a", ctrl), parts))).toEqual([10, [10, 21, 22, 23, 30, 41, 42, 50]]);
  });

  it("Zuklappen: aus dem markierten Teil wird das ganze Paket", () => {
    const s = trim(pick(22), open, shut, parts);
    expect(show(s)).toEqual([-1, [21, 22, 23]]);
    expect(s.anchor).toBe(-1);
  });

  it("Aufklappen ändert nichts", () => {
    const s = pick(-1, parts);
    expect(trim(s, shut, open, parts)).toBe(s);
  });

  it("ein neuer Teil gehört in einem zugeklappten Paket gleich dazu, in einem offenen nicht", () => {
    expect(show(trim(sel(-1, [21, 22]), shut, shut, parts))).toEqual([-1, [21, 22, 23]]);
    expect(show(trim(sel(-1, [21, 22]), open, open, parts))).toEqual([-1, [21, 22]]);
  });

  it("löst sich das Paket auf, übernimmt einer der Teile", () => {
    const alone = (row: number) => (row < 0 ? [] : [row]);
    expect(show(trim(sel(-1, [21, 22, 23]), shut, [10, 22, 30, 50], alone))).toEqual([22, [22]]);
    expect(show(trim(sel(-1, [21, 22, 23]), open, [10, 21, 30, 50], alone))).toEqual([21, [21]]);
  });

  it("verschwindet das Paket, übernimmt die nächste markierte Zeile", () => {
    expect(show(trim(sel(-1, [10, 21, 22, 23, 41, 42]), shut, [10, 30, -2, 50], parts))).toEqual([-2, [10, 41, 42]]);
  });

  it("bleibt vom Paket nur ein Teil markiert, ist er die aktuelle Zeile", () => {
    const pair = (row: number) => (row === -1 ? [21, 22] : [row]);
    const rows = [10, -1, 21, 22, 30];
    const s = byClick(pick(-1, pair), 21, rows, ctrl, pair);
    expect([show(s), s.anchor]).toEqual([[22, [22]], 22]);
    // auch neben anderen markierten Zeilen, und wenn die Auswahl erst dorthin wandert
    expect(show(byClick(sel(-1, [21, 22, 30]), 21, rows, ctrl, pair))).toEqual([22, [22, 30]]);
    expect(show(byClick(sel(10, [10, 22]), 10, rows, ctrl, pair))).toEqual([22, [22]]);
    // Filter „Fertig“: im offenen Paket taucht ein zweiter Teil auf
    const t = trim(sel(-1, [21]), [-1, 21], [-1, 21, 22], pair);
    expect([show(t), t.anchor]).toEqual([[21, [21]], 21]);
    expect(show(trim(sel(30, [22, 30]), rows, [10, -1, 21, 22], pair))).toEqual([22, [22]]);
  });

  it("ist nur ein Teil zu sehen, bleibt der Kopf die aktuelle Zeile", () => {
    const one = (row: number) => (row === -1 ? [22] : [row]);
    const s = pick(-1, one);
    expect(trim(s, [-1, 22], [-1, 22], one)).toBe(s);
  });

  it("Umschalt über den Kopf eines offenen Pakets nimmt nur die Teile im Bereich", () => {
    expect(show(byClick(pick(10), 21, open, shift, parts))).toEqual([21, [10, 21]]);
    expect(show(byClick(pick(22), 10, open, shift, parts))).toEqual([10, [10, 21, 22]]);
    expect(show(byClick(pick(10), 30, open, shift, parts))).toEqual([30, [10, 21, 22, 23, 30]]);
    // Beginnt oder endet der Bereich auf dem Kopf, gehört das ganze Paket dazu
    expect(show(byClick(pick(10), -1, open, shift, parts))).toEqual([-1, [10, 21, 22, 23]]);
    expect(show(byClick(pick(-1, parts), 10, open, shift, parts))).toEqual([10, [10, 21, 22, 23]]);
  });

  it("markState: alle, einige, keine", () => {
    const marked = new Set([21, 22]);
    expect([[21, 22], [22, 23], [23], []].map((ids) => markState(marked, ids))).toEqual(["all", "some", "none", "none"]);
  });
});
