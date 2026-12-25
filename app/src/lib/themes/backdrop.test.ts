// Lage des Hintergrundbilds: Es muss auf der Scheibe genau dort liegen, wo Windows es auf dem Schreibtisch zeigt.
import { describe, expect, it, vi } from "vitest";
import type { Backdrop } from "./blocks";

const api = vi.hoisted(() => ({ calls: [] as string[], heard: null as ((e: { payload: unknown }) => void) | null, off: 0, now: null as unknown, bytes: async (_id: string): Promise<ArrayBuffer> => new ArrayBuffer(4) }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args?: { image?: string }) => {
    api.calls.push(cmd + (args?.image ? ` ${args.image}` : ""));
    return cmd === "backdrop" ? api.now : api.bytes(args!.image!);
  },
}));
vi.mock("@tauri-apps/api/event", () => ({ listen: async (_: string, f: typeof api.heard) => (api.calls.push("listen"), (api.heard = f), () => void api.off++) }));

import { follow, placement, windowAt } from "./backdrop.svelte";

const screen: Backdrop = { window: { x: 2100, y: 200 }, monitor: { x: 1920, y: 0, w: 2560, h: 1440 }, desktop: { x: 0, y: 0, w: 4480, h: 1440 }, image: "a", fit: "fill", color: "#203040" };
const at = (fit: Backdrop["fit"], w: number, h: number, more: Partial<Backdrop> = {}) => placement({ ...screen, ...more, fit }, { w, h });

describe("Lage des Bilds", () => {
  it("Ausfüllen: deckt den Bildschirm ganz und bleibt mittig", () => {
    expect(at("fill", 1280, 1440)).toEqual([{ x: 0, y: -720, w: 2560, h: 2880 }]);
    expect(at("fill", 2560, 1440)).toEqual([{ x: 0, y: 0, w: 2560, h: 1440 }]);
  });
  it("Anpassen: ganz sichtbar, mit Rand", () => {
    expect(at("fit", 1440, 1440)).toEqual([{ x: 560, y: 0, w: 1440, h: 1440 }]);
  });
  it("Strecken und Zentriert", () => {
    expect(at("stretch", 100, 100)).toEqual([{ x: 0, y: 0, w: 2560, h: 1440 }]);
    expect(at("center", 1000, 1000)).toEqual([{ x: 780, y: 220, w: 1000, h: 1000 }]);
    expect(at("center", 4000, 2000)).toEqual([{ x: -720, y: -280, w: 4000, h: 2000 }]);
  });
  it("Kachel: in echter Größe von oben links, bis alles bedeckt ist", () => {
    const tiles = at("tile", 1000, 1000);
    expect(tiles).toHaveLength(6);
    expect(tiles.at(-1)).toEqual({ x: 2000, y: 1000, w: 1000, h: 1000 });
  });
  it("Kacheln aus einem winzigen Bild werden nie zu viele", () => {
    expect(at("tile", 1, 1).length).toBeLessThanOrEqual(4096);
  });
  it("Strecken über alle Bildschirme: jeder zeigt seinen Ausschnitt", () => {
    expect(at("span", 4480, 1440)).toEqual([{ x: -1920, y: 0, w: 4480, h: 1440 }]);
    // Ein Bildschirm links vom Hauptbildschirm
    expect(at("span", 4480, 1440, { desktop: { x: -1920, y: 0, w: 4480, h: 1440 }, monitor: { x: -1920, y: 0, w: 1920, h: 1080 } })).toEqual([{ x: 0, y: 0, w: 4480, h: 1440 }]);
  });
  it("ein Bild ohne Größe ergibt nichts", () => {
    expect(at("fill", 0, 0)).toEqual([]);
  });
  it("rechnet echte Pixel in die der Oberfläche um", () => {
    expect(windowAt(screen, 1.5)).toEqual({ x: 120, y: 200 / 1.5, mon: { w: 2560 / 1.5, h: 960 } });
  });
});

describe("Folgen", () => {
  const stage = () => ({ x: 0, y: 0, mon: { w: 1, h: 1 }, touch: vi.fn(), wallpaper: vi.fn() });
  const settle = () => new Promise((r) => setTimeout(r, 5));
  const paint = vi.fn(async (b: Backdrop, bytes: ArrayBuffer | null) => ({ b, bytes }) as unknown as HTMLCanvasElement);
  const start = async (now: Backdrop | null) => {
    Object.assign(api, { calls: [], heard: null, off: 0, now });
    paint.mockClear();
    const s = stage();
    const stop = follow(s, () => 1, paint);
    await settle();
    return { s, stop };
  };

  it("hört erst zu und fragt dann nach dem Stand", async () => {
    const { s } = await start(screen);
    expect(api.calls).toEqual(["listen", "backdrop", "backdrop_image a"]);
    expect(s).toMatchObject({ x: 180, y: 200 });
    expect(s.wallpaper).toHaveBeenCalledTimes(1);
  });
  it("lädt beim Verschieben kein Bild neu, bei einem anderen schon", async () => {
    const { s } = await start(screen);
    api.heard!({ payload: { ...screen, window: { x: 1930, y: 5 } } });
    await settle();
    expect(s).toMatchObject({ x: 10, y: 5 });
    expect(s.wallpaper).toHaveBeenCalledTimes(1);
    api.heard!({ payload: { ...screen, image: "b" } });
    await settle();
    expect(s.wallpaper).toHaveBeenCalledTimes(2);
  });
  it("ein langsames altes Bild überschreibt das neue nicht", async () => {
    let slow!: (b: ArrayBuffer) => void;
    api.bytes = (id) => (id === "a" ? new Promise((r) => (slow = r)) : Promise.resolve(new ArrayBuffer(8)));
    const { s } = await start(screen);
    api.heard!({ payload: { ...screen, image: "b" } });
    await settle();
    slow(new ArrayBuffer(4));
    await settle();
    expect(s.wallpaper).toHaveBeenCalledTimes(1);
    expect((s.wallpaper.mock.calls[0][0] as { b: Backdrop }).b.image).toBe("b");
    api.bytes = async () => new ArrayBuffer(4);
  });
  it("ohne Bild oder bei einem Fehler bleibt die Farbe", async () => {
    await start({ ...screen, image: null });
    expect(api.calls).not.toContain("backdrop_image a");
    expect(paint).toHaveBeenLastCalledWith(expect.anything(), null);
    api.bytes = async () => Promise.reject(new Error("weg"));
    const { s } = await start(screen);
    expect(paint).toHaveBeenLastCalledWith(expect.anything(), null);
    expect(s.wallpaper).toHaveBeenCalledTimes(1);
    api.bytes = async () => new ArrayBuffer(4);
  });
  it("meldet sich am Ende ab und fasst die Leinwand nicht mehr an", async () => {
    const { s, stop } = await start(screen);
    stop();
    await settle();
    expect(api.off).toBe(1);
    api.heard!({ payload: { ...screen, window: { x: 0, y: 0 } } });
    expect(s.x).toBe(180);
  });
});
