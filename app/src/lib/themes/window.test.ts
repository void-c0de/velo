import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ calls: [] as string[], missing: false }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    api.calls.push(cmd);
    if (api.missing) throw new Error(`Command ${cmd} not found`);
  },
}));
const native = (name: string) => async () => void api.calls.push(`fenster:${name}`);
vi.mock("@tauri-apps/api/window", () => ({
  getCurrentWindow: () => ({ minimize: native("minimize"), close: native("close"), startDragging: native("drag"), toggleMaximize: native("maximize") }),
}));
import { closeWindow, dragWindow, minimizeWindow, pressed, type Press } from "./window";

beforeEach(() => {
  api.calls = [];
  api.missing = false;
});

describe("Fensterknöpfe", () => {
  it("gehen über Velo, damit der Effekt läuft", async () => {
    await minimizeWindow();
    await closeWindow();
    await dragWindow();
    expect(api.calls).toEqual(["window_minimize", "window_close", "window_drag"]);
  });

  it("fallen auf das normale Fenster zurück, wenn der Befehl fehlt", async () => {
    api.missing = true;
    await minimizeWindow();
    await closeWindow();
    await dragWindow();
    expect(api.calls.filter((c) => c.startsWith("fenster:"))).toEqual(["fenster:minimize", "fenster:close", "fenster:drag"]);
  });
});

describe("Druck auf die freie Fläche oben", () => {
  const bar: Press = { button: 0, detail: 1, zone: "titlebar" };
  const top: Press = { button: 0, detail: 1, zone: "top" };
  const off = { wobble: false, floating: false };

  it("überlässt die Titelleiste ohne Wackeln ganz Tauri", () => {
    expect(pressed(bar, off)).toBeNull();
    expect(pressed({ ...bar, detail: 2 }, off)).toBeNull();
    expect(pressed(bar, { wobble: false, floating: true })).toBeNull();
  });

  it("zieht mit Wackeln selbst und maximiert beim Doppelklick", () => {
    const on = { wobble: true, floating: false };
    expect(pressed(bar, on)).toBe("wobble");
    expect(pressed({ ...bar, detail: 2 }, on)).toBe("maximize");
    expect(pressed({ ...bar, detail: 3 }, on)).toBeNull();
    expect(pressed({ ...bar, button: 2 }, on)).toBeNull();
    expect(pressed({ ...bar, zone: null }, on)).toBeNull();
  });

  it("zieht bei schwebenden Karten auch neben der Titelleiste", () => {
    expect(pressed(top, off)).toBeNull();
    expect(pressed(top, { wobble: true, floating: false })).toBeNull();
    expect(pressed(top, { wobble: false, floating: true })).toBe("drag");
    expect(pressed(top, { wobble: true, floating: true })).toBe("wobble");
    expect(pressed({ ...top, detail: 2 }, { wobble: false, floating: true })).toBe("maximize");
  });
});
