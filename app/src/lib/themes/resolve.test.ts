import { describe, expect, it } from "vitest";
import { BLOCKS, DEFAULT_LOOK, type Block, type Blocks, type LookSettings } from "./blocks";
import { PRESETS } from "./presets";
import { complete, resolve, windowRadius } from "./resolve";

const look = (theme: string, own: Record<string, string> = {}) => ({ theme, own });
const preset = (id: string) => PRESETS.find((p) => p.id === id)!.blocks;

describe("Presets", () => {
  it("melden sich von selbst an, der gewohnte Look steht vorn", () => {
    expect(PRESETS.map((p) => p.id)).toEqual(expect.arrayContaining(["standard", "liquid", "plasma", "aurora", "aero", "prisma", "rain"]));
    expect(PRESETS[0].id).toBe("standard");
    expect(PRESETS.map((p) => p.order)).toEqual(PRESETS.map((p) => p.order).toSorted((a, b) => a - b));
    expect(new Set(PRESETS.map((p) => p.id)).size).toBe(PRESETS.length);
  });

  it("nennen jeden Baustein mit einem gültigen Wert", () => {
    for (const p of PRESETS) {
      expect(Object.keys(p.blocks).toSorted(), p.id).toEqual(Object.keys(BLOCKS).toSorted());
      for (const [b, v] of Object.entries(p.blocks)) expect(BLOCKS[b as Block] as readonly string[], `${p.id}.${b}`).toContain(v);
    }
  });

  it("standard ist genau der gewohnte Look", () => {
    const velo = Object.fromEntries((["primary", "button", "tool", "field", "toggle", "popup", "row", "bar", "fileicon", "nav"] as const).map((b) => [b, "velo"]));
    expect(preset("standard")).toEqual({
      palette: "velo", tone: "dark", scene: "window", glass: "none", layout: "classic", controls: "windows", corners: "round", density: "normal",
      ...velo, graph: "area", font: "system", icons: "line",
    });
  });
});

describe("resolve", () => {
  it("nimmt das Preset und legt die eigenen Bausteine darüber", () => {
    const r = resolve(look("aero", { bar: "flat", controls: "mac" }));
    expect(r.theme).toBe("aero");
    expect(r.blocks).toEqual({ ...preset("aero"), bar: "flat", controls: "mac" });
    expect(r.inherited).toEqual(preset("aero"));
    expect(r.accent).toBeNull();
  });

  it("behält die eigene Wahl beim Wechsel des Themes", () => {
    const own = { primary: "gloss", accent: "#ff8800" };
    for (const p of PRESETS) {
      const r = resolve(look(p.id, own));
      expect(r.blocks).toEqual({ ...p.blocks, primary: "gloss" });
      expect(r.accent).toBe("#ff8800");
    }
  });

  it("fällt bei unbekanntem Theme auf standard zurück", () => {
    for (const id of ["gibt-es-nicht", "", "constructor", "__proto__", "toString"]) {
      expect(resolve(look(id)).theme, id).toBe("standard");
      expect(resolve(look(id)).blocks, id).toEqual(preset("standard"));
    }
  });

  it("nimmt bei unbekanntem Wert den des Themes", () => {
    expect(resolve(look("plasma", { bar: "kommt-noch", tone: "", font: "constructor", scene: "length" })).blocks).toEqual(preset("plasma"));
    expect(resolve({ theme: "plasma", own: { bar: 7, nav: null } as never }).blocks).toEqual(preset("plasma"));
  });

  it("lässt sich von fremden Schlüsseln nicht stören", () => {
    const own = JSON.parse('{"constructor":"x","__proto__":{"bar":"flat"},"toString":"y","kommt_erst_noch":"z"}');
    const r = resolve({ theme: "rain", own });
    expect(r.blocks).toEqual(preset("rain"));
    expect(Object.keys(r.blocks)).toHaveLength(Object.keys(BLOCKS).length);
    expect(({} as Partial<Blocks>).bar).toBeUndefined();
  });

  it("nimmt eine freie Farbe nur als #rrggbb", () => {
    expect(resolve(look("standard", { accent: "#A1b2C3" })).accent).toBe("#a1b2c3");
    for (const bad of ["#fff", "red", "#12345g", "#1234567", "url(x)", "#123456;color:red", " #123456"]) expect(resolve(look("standard", { accent: bad })).accent, bad).toBeNull();
  });

  it("verändert weder Preset noch Einstellung", () => {
    const before = structuredClone(preset("liquid"));
    const own = Object.freeze({ bar: "flat" });
    resolve({ theme: "liquid", own }).blocks.tone = "light";
    expect(preset("liquid")).toEqual(before);
  });
});

describe("complete", () => {
  it("ergänzt, was fehlt", () => {
    expect(complete(undefined)).toEqual(DEFAULT_LOOK);
    expect(complete(null)).toEqual(DEFAULT_LOOK);
    expect(complete({ theme: "aero", own: { bar: "flat" } } as Partial<LookSettings>)).toEqual({ ...DEFAULT_LOOK, theme: "aero", own: { bar: "flat" } });
    expect(complete({ theme: "aero", own: null, saved: null } as never)).toEqual({ ...DEFAULT_LOOK, theme: "aero" });
  });

  it("lässt die Vorgabe unberührt", () => {
    complete(undefined).own.bar = "flat";
    complete(undefined).saved.push({ name: "x", theme: "aero", own: {} });
    expect(DEFAULT_LOOK.own).toEqual({});
    expect(DEFAULT_LOOK.saved).toEqual([]);
  });
});

describe("Eckenradius des Fensters", () => {
  it("bleibt beim gewohnten Look wie bei Windows", () => expect(windowRadius({ layout: "classic", corners: "round" })).toBe(8));
  it("ist eckig immer null und wächst mit der Rundung", () => {
    for (const layout of BLOCKS.layout) {
      const r = BLOCKS.corners.map((corners) => windowRadius({ layout, corners }));
      expect(r[0]).toBe(0);
      expect(r).toEqual(r.toSorted((a, b) => a - b));
    }
  });
});
