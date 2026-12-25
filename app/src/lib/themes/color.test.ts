import { describe, expect, it } from "vitest";
import { accentVars, contrast, over, parseColor, parseHex } from "./color";

/** Farbwürfel samt Rändern, 9 Stufen je Kanal */
const cube: string[] = [];
const steps = [0, 32, 64, 96, 128, 160, 192, 224, 255];
for (const r of steps) for (const g of steps) for (const b of steps) cube.push("#" + [r, g, b].map((v) => v.toString(16).padStart(2, "0")).join(""));

describe("Farbe", () => {
  it("rechnet den Kontrast wie WCAG", () => {
    expect(contrast("#000000", "#ffffff")).toBeCloseTo(21, 5);
    expect(contrast("#777777", "#ffffff")).toBeCloseTo(4.48, 2);
    expect(parseHex("#ff8000")).toEqual([1, 128 / 255, 0]);
  });

  it("hält die Schrift auf jeder freien Farbe lesbar, auch am Ende des Verlaufs", () => {
    for (const tone of ["dark", "light"] as const)
      for (const c of cube) {
        const v = accentVars(c, tone);
        expect(v["--accent"]).toBe(c);
        expect(contrast(v["--on-accent"], c), `${c} ${tone}`).toBeGreaterThanOrEqual(4.5);
        expect(contrast(v["--on-accent"], v["--accent-2"]), `${c} → ${v["--accent-2"]} ${tone}`).toBeGreaterThanOrEqual(4.5);
      }
  });

  it("leitet alle Farben ab, die am Akzent hängen", () => {
    expect(Object.keys(accentVars("#ff8800", "dark")).toSorted()).toEqual(["--accent", "--accent-2", "--accent-glow", "--accent-soft", "--flow", "--knob", "--on-accent"]);
    expect(accentVars("#ff8800", "dark")["--accent-soft"]).toMatch(/^rgba\(255, 136, 0, 0\.\d+\)$/);
  });
});

describe("Farben aus dem fertig gebauten CSS", () => {
  it("versteht die Kurzformen, die beim Bauen entstehen", () => {
    expect(parseColor("#fff")).toEqual([1, 1, 1, 1]);
    expect(parseColor(" #0008 ")).toEqual([0, 0, 0, 136 / 255]);
    expect(parseColor("#ff000080")).toEqual([1, 0, 0, 128 / 255]);
    expect(parseColor("rgba(255, 0, 0, 0.5)")).toEqual([1, 0, 0, 0.5]);
    expect(parseColor("rgb(255 0 0 / 50%)")).toEqual([1, 0, 0, 0.5]);
    expect(parseColor("quatsch")).toBeNull();
  });
  it("legt sie genauso auf den Grund wie die Langform", () => {
    expect(over("#ffffff80", "#000000")).toBe(over("rgba(255, 255, 255, 0.502)", "#000000"));
    expect(over("#fff", "#000000")).toBe("#ffffff");
  });
});
