// Zustand des Themes gegen ein nachgestelltes Backend.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { DEFAULT_LOOK, type LookSettings } from "./blocks";

const api = vi.hoisted(() => ({ calls: [] as { cmd: string; args: Record<string, unknown> }[], look: undefined as unknown, radius: null as number | null }));
vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {},
  invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
    api.calls.push({ cmd, args });
    if (cmd === "get_settings") return { download_dir: "C:/D", window_effect: "acrylic", ...(api.look ? { look: api.look } : {}) };
    if (cmd === "apply_look") return api.radius;
    if (cmd === "set_settings") return { interface: null, ip: null, blocked: false };
    if (cmd === "net_status") return { interface: null, ip: null, blocked: false };
    return [];
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

async function load(look?: Partial<LookSettings>) {
  vi.resetModules();
  api.look = look;
  const { dl } = await import("../downloads.svelte");
  const { theme } = await import("./theme.svelte");
  await dl.init();
  api.calls.length = 0;
  return { dl, theme };
}
const writes = () => api.calls.filter((c) => c.cmd === "set_settings").map((c) => (c.args.settings as { look: LookSettings }).look);
const settle = () => vi.advanceTimersByTimeAsync(1000);

beforeEach(() => void vi.useFakeTimers());

describe("Theme", () => {
  it("ergänzt eine alte Einstellung ohne Look", async () => {
    const { theme } = await load();
    expect(theme.settings).toEqual(DEFAULT_LOOK);
    expect(theme.presets[0].id).toBe("standard");
    expect(theme.blocks).toEqual(theme.presets[0].blocks);
  });

  it("wechselt das Theme und behält die eigene Wahl", async () => {
    const { theme } = await load();
    theme.swap("bar", "gloss");
    theme.choose("plasma");
    expect(theme.settings).toMatchObject({ theme: "plasma", own: { bar: "gloss" } });
    expect(theme.blocks.bar).toBe("gloss");
    expect(theme.inherited.bar).toBe("breeze");
    theme.swap("bar", null);
    expect(theme.settings.own).toEqual({});
    expect(theme.blocks.bar).toBe("breeze");
    await settle();
    expect(writes().at(-1)).toMatchObject({ theme: "plasma", own: {} });
  });

  it("fasst schnelle Änderungen zusammen", async () => {
    const { theme } = await load();
    for (let i = 10; i < 60; i++) {
      theme.accent(`#ff00${i}`);
      await vi.advanceTimersByTimeAsync(10);
    }
    expect(theme.settings.own.accent).toBe("#ff0059");
    await settle();
    expect(writes()).toHaveLength(1);
    expect(writes()[0].own).toEqual({ accent: "#ff0059" });
    theme.accent(null);
    await settle();
    expect(writes().at(-1)!.own).toEqual({});
  });

  it("probiert aus, ohne zu speichern", async () => {
    const { theme } = await load({ theme: "aero", own: { nav: "flat" } });
    theme.preview("nav", "outline");
    theme.preview("bar", "blocks");
    expect(theme.blocks).toMatchObject({ nav: "outline", bar: "blocks" });
    expect(theme.settings.own).toEqual({ nav: "flat" });
    theme.preview("bar", null);
    expect(theme.blocks).toMatchObject({ nav: "outline", bar: "gloss" });
    theme.preview("nav", null);
    expect(theme.blocks.nav).toBe("flat");
    await settle();
    expect(writes()).toEqual([]);
  });

  it("eine Änderung beendet das Ausprobieren", async () => {
    const { theme } = await load();
    theme.preview("bar", "blocks");
    theme.swap("bar", "flat");
    expect(theme.blocks.bar).toBe("flat");
  });

  it("speichert, lädt und entfernt eigene Themes", async () => {
    const { theme } = await load({ theme: "rain", own: { bar: "flat", accent: "#112233" } });
    theme.save("  Meins ");
    theme.save("");
    expect(theme.settings.saved).toEqual([{ name: "Meins", theme: "rain", own: { bar: "flat", accent: "#112233" } }]);
    theme.reset();
    expect(theme.settings).toMatchObject({ theme: "rain", own: {} });
    theme.choose("aero");
    theme.load(theme.settings.saved[0]);
    expect(theme.settings).toMatchObject({ theme: "rain", own: { bar: "flat", accent: "#112233" } });
    // Das Gespeicherte ändert sich nicht mit
    theme.swap("bar", "gloss");
    expect(theme.settings.saved[0].own.bar).toBe("flat");
    theme.save("Meins");
    expect(theme.settings.saved.map((s) => s.own.bar)).toEqual(["gloss"]);
    theme.remove("Meins");
    expect(theme.settings.saved).toEqual([]);
    await settle();
    expect(writes().at(-1)!.saved).toEqual([]);
  });

  it("ändert nur, was zum Look gehört, und lässt Unbekanntes stehen", async () => {
    const { theme } = await load({ theme: "liquid", own: { kommt_erst_noch: "x" }, wobble: true });
    theme.change({ motion: "calm" });
    theme.swap("bar", "flat");
    await settle();
    expect(writes().at(-1)).toEqual({ ...DEFAULT_LOOK, theme: "liquid", own: { kommt_erst_noch: "x", bar: "flat" }, motion: "calm", wobble: true });
  });

  it("sagt dem Fenster Material, Ecken und Ton", async () => {
    const { theme } = await load();
    expect(theme.window).toEqual({ material: "acrylic", radius: 8, light: false });
    theme.choose("aero");
    expect(theme.window).toMatchObject({ material: "none", light: true });
  });

  it("richtet die Ecken nach dem, was Windows wirklich rundet", async () => {
    const vars = new Map<string, string>();
    const style = { setProperty: (k: string, v: string) => vars.set(k, v), removeProperty: (k: string) => vars.delete(k), [Symbol.iterator]: () => vars.keys() };
    vi.stubGlobal("document", { documentElement: { dataset: {}, style } });
    vi.stubGlobal("getComputedStyle", () => ({ getPropertyValue: () => "" }));
    const { theme } = await load({ theme: "plasma" });
    api.radius = 8;
    expect(theme.window.radius).toBe(9);
    theme.apply();
    expect(vars.get("--window-radius")).toBe("9px");
    await settle();
    theme.apply();
    expect(vars.get("--window-radius")).toBe("8px");
    expect(theme.look?.radius).toBe(8);
    theme.maximized = true;
    theme.apply();
    expect(vars.get("--window-radius")).toBe("0px");
    api.radius = null;
    vi.unstubAllGlobals();
  });

  it("zählt nur, was wirklich getauscht ist, und kein Ausprobieren", async () => {
    const { theme } = await load({ theme: "aero", own: { nav: "flat", accent: "#112233", kommt_erst_noch: "x", bar: "gibt-es-nicht" } });
    expect(theme.swapped.toSorted()).toEqual(["accent", "nav"]);
    theme.preview("row", "outline");
    expect(theme.blocks.row).toBe("outline");
    expect(theme.settled.row).toBe("gloss");
    expect(theme.swapped).toHaveLength(2);
    theme.reset();
    expect(theme.swapped).toEqual([]);
  });

  it("erkennt das eigene Theme, das gerade gilt", async () => {
    const { theme } = await load({ theme: "rain", own: { bar: "flat", nav: "gloss" } });
    theme.save("Meins");
    const saved = theme.settings.saved[0];
    expect(theme.uses(saved)).toBe(true);
    theme.swap("bar", null);
    expect(theme.uses(saved)).toBe(false);
    theme.swap("bar", "flat");
    expect(theme.uses(saved)).toBe(true);
    theme.choose("aero");
    expect(theme.uses(saved)).toBe(false);
  });

  it("zeigt die Farbe des Themes, auch wenn eine eigene gewählt ist", async () => {
    const { theme } = await load({ own: { accent: "#112233" } });
    expect(theme.color).toBe("#112233");
    theme.preview("accent", "");
    expect(theme.color).toBeNull();
    theme.preview("accent", null);
    expect(theme.color).toBe("#112233");
  });
});
