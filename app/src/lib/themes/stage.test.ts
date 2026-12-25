import { describe, expect, it } from "vitest";
import { pace } from "./stage";

const shown = { focused: true, hidden: false, reduced: false };
describe("Takt der Leinwand", () => {
  it("voll höchstens 60, ruhig 30 Bilder mit halbem Tempo", () => {
    expect(pace("full", shown)).toEqual({ fps: 60, speed: 1 });
    expect(pace("calm", shown)).toEqual({ fps: 30, speed: 0.5 });
  });
  it("ohne Fokus höchstens 20, unsichtbar gar nicht", () => {
    expect(pace("full", { ...shown, focused: false })).toEqual({ fps: 20, speed: 1 });
    expect(pace("calm", { ...shown, focused: false })).toEqual({ fps: 20, speed: 0.5 });
    for (const motion of ["full", "calm", "still"] as const) expect(pace(motion, { ...shown, hidden: true }).fps).toBe(0);
  });
  it("Standbild und „Bewegung reduzieren“: nichts bewegt sich von selbst", () => {
    expect(pace("still", shown).speed).toBe(0);
    expect(pace("full", { ...shown, reduced: true })).toEqual(pace("still", shown));
  });
});
