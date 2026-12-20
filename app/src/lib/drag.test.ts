import { describe, expect, it } from "vitest";
import { dropIndex, dropZone, edgeSpeed, movedEnough } from "./drag";

describe("Ziehen", () => {
  it("kleine Wackler bleiben ein Klick", () => {
    expect([movedEnough(0, 5), movedEnough(-4, 4), movedEnough(0, -6), movedEnough(5, 5)]).toEqual([false, false, true, true]);
  });

  it("dropIndex: die nächste Lücke, auch weit unten und am Ende", () => {
    const at = (y: number) => dropIndex(y, 72, [0, 500]);
    expect([0, 35, 37, 72, 109].map(at)).toEqual([0, 0, 1, 1, 2]);
    // 300 Zeilen weggerollt
    expect(at(300 * 72 + 10)).toBe(300);
    expect([at(-50), at(1e6)]).toEqual([0, 500]);
    expect([dropIndex(0, 72, [2, 4]), dropIndex(999, 72, [2, 4])]).toEqual([2, 4]);
  });

  it("dropZone: nur zwischen verschiebbaren Zeilen", () => {
    expect(dropZone([8, 1, 2, 9], new Set([1, 2]))).toEqual([1, 3]);
    expect(dropZone([8, 9], new Set([1]))).toBeNull();
  });

  it("edgeSpeed: in der Mitte nichts, am Rand schneller, draußen am schnellsten", () => {
    expect(edgeSpeed(300, 600)).toBe(0);
    expect(edgeSpeed(50, 600)).toBeLessThan(0);
    expect(edgeSpeed(10, 600)).toBeLessThan(edgeSpeed(50, 600));
    expect(edgeSpeed(-500, 600)).toBe(-edgeSpeed(1100, 600));
    expect(edgeSpeed(590, 600)).toBeGreaterThan(0);
    // Winziges Fenster: oben und unten überschneiden sich nicht
    expect(edgeSpeed(40, 80)).toBe(0);
  });
});
