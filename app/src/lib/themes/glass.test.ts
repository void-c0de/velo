import { describe, expect, it } from "vitest";
import { BLOCKS, type Blocks } from "./blocks";
import { contrast, over, type Rgb } from "./color";
import { compose, needsStage, shade, type Paint } from "./glass";
import { PRESETS } from "./presets";

const paint: Paint = { base: [0.1, 0.11, 0.14], panel: [0.15, 0.16, 0.2], accent: [0.3, 0.6, 1], dim: "rgba(255, 255, 255, 0.74)", faint: "rgba(255, 255, 255, 0.56)" };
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

describe("Lesbarkeit", () => {
  const raw = import.meta.glob<string>("./css/palette/*.css", { query: "?raw", import: "default", eager: true });
  const glassCss = import.meta.glob<string>("./css/glass/*.css", { query: "?raw", import: "default", eager: true });
  const hex = (c: Rgb) => "#" + c.map((v) => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, "0")).join("");
  const rgb = (c: string) => [1, 3, 5].map((i) => parseInt(c.slice(i, i + 2), 16) / 255) as Rgb;
  /** Weiß, Schwarz und kräftige Farben. Bei bunten Flächen täuscht die Helligkeit am ehesten. */
  const PICTURES: Rgb[] = [[1, 1, 1], [0, 0, 0], [0.5, 0.5, 0.5], [1, 0, 0], [0, 1, 0], [0, 0, 1], [1, 1, 0], [0, 1, 1], [1, 0, 1]];

  it("jede Mischung bleibt vor jedem Bild lesbar", () => {
    let count = 0;
    const bad = new Map<string, number>();
    for (const palette of BLOCKS.palette)
      for (const tone of BLOCKS.tone) {
        const css = raw[`./css/palette/${palette}.css`].split(`[data-tone="${tone}"]`)[1].split("}")[0];
        const seen = new Set<string>(); // viele Mischungen teilen sich dieselbe Fläche
        for (const scene of BLOCKS.scene) for (const glass of BLOCKS.glass) for (const layout of BLOCKS.layout) for (const corners of BLOCKS.corners) {
          const b: Blocks = { ...standard, palette, tone, scene, glass, layout, corners, field: "glass", tool: "glass" };
          if (!needsStage(b)) continue;
          // Eine Glassorte darf die Schrift einer Palette kräftigen
          const more = glassCss[`./css/glass/${glass}.css`]?.split(`[data-palette="${palette}"][data-tone="${tone}"]`)[1]?.split("}")[0] ?? "";
          const v = (name: string) => (more.match(new RegExp(`${name}: ([^;]+);`)) ?? css.match(new RegExp(`${name}: ([^;]+);`)))![1];
          const look = compose(b, { base: rgb(v("--base")), panel: rgb(v("--panel")), accent: rgb(v("--accent")), dim: v("--text-dim"), faint: v("--text-faint") });
          count++;
          // Bei „offen“ malt Windows den Grund. Unsere Scheiben tönen ihn nur in Richtung der Palette.
          const grounds = look.open ? [] : [look.window, ...look.kinds].filter((g) => !seen.has(JSON.stringify([g, look.limit])) && seen.add(JSON.stringify([g, look.limit]))).flatMap((g) => PICTURES.flatMap((p) => [shade(p, g, look, 0), shade(p, g, look, 1)]));
          for (const g of grounds.map(hex))
            for (const [ink, min] of [["--text", 4.5], ["--text-dim", 4.5], ["--text-faint", 3]] as const) {
              const c = contrast(over(v(ink), g), g);
              const key = `${palette} ${tone} ${scene} ${glass} ${ink}`;
              if (c < min) bad.set(key, Math.min(bad.get(key) ?? 99, c));
            }
        }
      }
    expect(count).toBeGreaterThan(4000);
    expect([...bad].slice(0, 12)).toEqual([]);
  });

  it("die Grenze lässt ruhige Flächen, wie sie sind", () => {
    const look = compose({ ...standard, scene: "wallpaper", glass: "soft" }, paint);
    const dark: Rgb = [0.05, 0.06, 0.1];
    const g = { ...look.window, sat: 1, tint: [0, 0, 0, 0] as [number, number, number, number] };
    shade(dark, g, look, 0).forEach((c, i) => expect(c).toBeCloseTo(dark[i], 5));
  });
});

describe("Mischungen ohne tote Fälle", () => {
  const look = (b: Partial<Blocks>) => compose({ ...standard, ...b }, paint);
  it("ein bewegter Hintergrund bleibt unter Text ruhig und zwischen Karten klar", () => {
    expect(look({ scene: "aurora", glass: "none" }).window.blur).toBeGreaterThan(1);
    expect(look({ scene: "aurora", glass: "soft", layout: "classic" }).window.blur).toBeGreaterThan(1);
    expect(look({ scene: "aurora", glass: "solid", layout: "classic" }).window.blur).toBeGreaterThan(1);
    expect(look({ scene: "aurora", glass: "soft", layout: "floating" }).window.blur).toBe(0);
  });
  it("Lackglanz bleibt auch vor bewegtem Hintergrund", () => {
    expect(look({ scene: "rain", glass: "gloss" }).window.gloss).toBeGreaterThan(0);
  });
  it("nur Hintergrundbild und Regen brauchen das Bild von Windows", () => {
    for (const scene of BLOCKS.scene) expect(look({ scene, glass: "soft" }).picture, scene).toBe(scene === "wallpaper" || scene === "rain");
  });
});
