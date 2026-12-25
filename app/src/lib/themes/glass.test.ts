import { describe, expect, it } from "vitest";
import { BLOCKS, type Blocks } from "./blocks";
import { compose, needsStage, type Paint } from "./glass";
import { PRESETS } from "./presets";

const paint: Paint = { base: [0.1, 0.11, 0.14], panel: [0.15, 0.16, 0.2], accent: [0.3, 0.6, 1] };
const standard = PRESETS[0].blocks;
const all: Blocks[] = [];
for (const scene of BLOCKS.scene) for (const glass of BLOCKS.glass) for (const layout of BLOCKS.layout) for (const tone of BLOCKS.tone) all.push({ ...standard, scene, glass, layout, tone, field: "glass", tool: "glass" });

describe("Leinwand", () => {
  it("läuft nur, wenn Hintergrund oder Glas sie brauchen", () => {
    expect(needsStage(standard)).toBe(false);
    for (const b of all) expect(needsStage(b), `${b.scene} ${b.glass}`).toBe(!(["window", "plain"].includes(b.scene) && ["none", "solid"].includes(b.glass)));
  });

  it("bekommt für jede Mischung brauchbare Werte", () => {
    for (const b of all) {
      const look = compose(b, paint);
      expect(look.kinds.length).toBeLessThanOrEqual(3);
      expect(look.light).toBe(b.tone === "light");
      for (const [selector, kind] of look.panes) {
        expect(selector).not.toBe("");
        expect(look.kinds[kind - 1], `${b.scene} ${b.glass} ${b.layout}`).toBeDefined();
      }
      for (const g of [look.window, ...look.kinds]) for (const n of Object.values(g).flat()) expect(Number.isFinite(n)).toBe(true);
    }
  });

  it("zeichnet Scheiben nur bei echtem Glas und Werkzeuge nur, wenn sie aus Glas sind", () => {
    const panes = (b: Partial<Blocks>) => compose({ ...standard, scene: "wallpaper", ...b }, paint).panes.map((p) => p[0]);
    expect(panes({ glass: "none", layout: "floating", field: "glass" })).toEqual([]);
    expect(panes({ glass: "solid", layout: "floating", field: "glass" })).toEqual([]);
    expect(panes({ glass: "soft", layout: "floating" })).toContain("nav");
    expect(panes({ glass: "soft", layout: "floating" }).join()).not.toMatch(/add|icon-btn/);
    expect(panes({ glass: "soft", layout: "floating", field: "glass" }).join()).toMatch(/add/);
    expect(panes({ glass: "soft", layout: "floating", tool: "glass" }).join()).toMatch(/icon-btn/);
    expect(panes({ glass: "soft", layout: "framed" })).toContain(".content");
  });

  it("lässt bei Fensterglas das Glas von Windows durch", () => {
    expect(compose({ ...standard, glass: "liquid" }, paint).open).toBe(true);
    expect(compose({ ...standard, scene: "wallpaper", glass: "liquid" }, paint).open).toBe(false);
  });
});
