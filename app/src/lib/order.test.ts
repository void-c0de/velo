import { describe, expect, it } from "vitest";
import { applyMove, moveKey, planDrop, planMove, possibleMoves, queueOrder, type Move } from "./order";
import type { DlState } from "./types";

const all = [1, 2, 3, 4, 5];
const plan = (ids: number[], to: Move, visible = all, order = all) => planMove(order, visible, ids, to);
/** Reihenfolge danach, null ohne Änderung */
const after = (ids: number[], to: Move, visible = all, order = all) => {
  const p = plan(ids, to, visible, order);
  return p && applyMove(order, p.ids, p.before);
};

describe("Reihenfolge der Warteschlange", () => {
  it("nur Unfertiges, das nicht läuft, nach Platz", () => {
    const i = (id: number, state: DlState, position: number | null) => ({ id, state, position });
    expect(queueOrder([i(1, "queued", 5), i(2, "running", 1), i(3, "paused", 2), i(4, "done", 3), i(5, "failed", 4), i(6, "queued", null)])).toEqual([3, 5, 1, 6]);
  });

  it("ein Eintrag: ein Schritt, ganz nach oben, ganz nach unten", () => {
    expect(plan([3], "up")).toEqual({ ids: [3], before: 2 });
    expect(plan([3], "down")).toEqual({ ids: [3], before: 5 });
    expect(plan([4], "down")).toEqual({ ids: [4], before: null });
    expect(plan([3], "top")).toEqual({ ids: [3], before: 1 });
    expect(plan([3], "bottom")).toEqual({ ids: [3], before: null });
  });

  it("an den Enden gibt es nichts zu tun", () => {
    for (const to of ["up", "top"] as const) expect(plan([1, 2], to)).toBeNull();
    for (const to of ["down", "bottom"] as const) expect(plan([4, 5], to)).toBeNull();
    expect(plan(all, "up")).toBeNull();
    expect(plan([], "up")).toBeNull();
    expect(plan([99], "top")).toBeNull();
  });

  it("mehrere wandern als Block in ihrer Reihenfolge, Lücken schließen sich", () => {
    expect(after([4, 2], "up")).toEqual([2, 4, 1, 3, 5]);
    expect(after([4, 2], "down")).toEqual([1, 3, 5, 2, 4]);
    expect(after([5, 3], "top")).toEqual([3, 5, 1, 2, 4]);
    expect(after([1, 3], "bottom")).toEqual([2, 4, 5, 1, 3]);
    // am Rand rückt der Block nur zusammen
    expect(after([1, 3], "up")).toEqual([1, 3, 2, 4, 5]);
    expect(after([3, 5], "down")).toEqual([1, 2, 4, 3, 5]);
  });

  it("ein Schritt geht am sichtbaren Nachbarn vorbei", () => {
    expect(after([4], "up", [1, 4, 5])).toEqual([4, 1, 2, 3, 5]);
    expect(after([1], "down", [1, 4, 5])).toEqual([2, 3, 4, 1, 5]);
    // oberster sichtbarer: ein Schritt täte scheinbar nichts, ganz nach oben schon
    expect(plan([3], "up", [3, 5])).toBeNull();
    expect(plan([3], "top", [3, 5])).toEqual({ ids: [3], before: 1 });
    expect(plan([3, 5], "down", [3, 5])).toBeNull();
  });

  it("possibleMoves nennt nur, was etwas ändert", () => {
    expect(possibleMoves(all, all, [1])).toEqual(["down", "bottom"]);
    expect(possibleMoves(all, all, [3])).toEqual(["top", "up", "down", "bottom"]);
    expect(possibleMoves([1], [1], [1])).toEqual([]);
  });

  it("applyMove: fehlt das Ziel, kommt der Block nach vorn", () => {
    expect(applyMove([1, 2, 3], [3], 99)).toEqual([3, 1, 2]);
    expect(applyMove([1, 2, 3], [1], null)).toEqual([2, 3, 1]);
  });
});

describe("Ziehen mit der Maus", () => {
  const drop = (ids: number[], slot: number, visible = all, order = all) => {
    const p = planDrop(order, visible, ids, slot);
    return p && applyMove(order, p.ids, p.before);
  };

  it("landet an der Linie", () => {
    expect(drop([4], 1)).toEqual([1, 4, 2, 3, 5]);
    expect(drop([1], 3)).toEqual([2, 3, 1, 4, 5]);
    expect(drop([2], 0)).toEqual([2, 1, 3, 4, 5]);
    expect(drop([2], 5)).toEqual([1, 3, 4, 5, 2]);
  });

  it("an der alten Stelle ändert sich nichts", () => {
    for (const slot of [2, 3]) expect(drop([3], slot)).toBeNull();
    expect(drop(all, 2)).toBeNull();
    expect(drop([], 2)).toBeNull();
    expect(drop([9], 2)).toBeNull();
  });

  it("mehrere wandern zusammen, auch wenn die Linie zwischen ihnen liegt", () => {
    expect(drop([5, 1], 3)).toEqual([2, 3, 1, 5, 4]);
    expect(drop([2, 4], 3)).toEqual([1, 3, 2, 4, 5]);
    expect(drop([2, 4], 4)).toEqual([1, 3, 2, 4, 5]);
  });

  it("Laufendes und Fertiges in der Liste zählt nicht als Ziel", () => {
    // 8 läuft und steht oben, 9 ist fertig und steht unten
    const visible = [8, 1, 2, 3, 9];
    const order = [1, 2, 3];
    expect(drop([3], 0, visible, order)).toEqual([3, 1, 2]);
    expect(drop([1], 5, visible, order)).toEqual([2, 3, 1]);
    // Inzwischen gestartet: nicht mehr zu verschieben
    expect(drop([8], 3, visible, order)).toBeNull();
  });

  it("Ausgeblendetes bleibt hinter seinem Nachbarn", () => {
    // 3 und 5 sind gerade nicht zu sehen
    expect(drop([1], 3, [1, 2, 4])).toEqual([2, 3, 4, 1, 5]);
    expect(drop([4], 2, [1, 2, 4])).toBeNull();
  });
});

describe("moveKey", () => {
  const key = (k: string, mods = {}) => ({ key: k, altKey: true, ctrlKey: false, shiftKey: false, ...mods });
  it("nur Alt mit Pfeil, Pos1 und Ende", () => {
    expect(["ArrowUp", "ArrowDown", "Home", "End", "a"].map((k) => moveKey(key(k)))).toEqual(["up", "down", "top", "bottom", null]);
    expect(moveKey(key("ArrowUp", { altKey: false }))).toBeNull();
    expect(moveKey(key("ArrowUp", { ctrlKey: true }))).toBeNull();
    expect(moveKey(key("ArrowUp", { shiftKey: true }))).toBeNull();
  });
});
