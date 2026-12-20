import { beforeEach, describe, expect, it, vi } from "vitest";
import type { ExtensionStatus } from "./extension.svelte";

const api = vi.hoisted(() => ({ status: null as unknown, heard: () => {} }));
vi.mock("@tauri-apps/api/core", () => ({ invoke: async () => api.status }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async (_: string, f: () => void) => void (api.heard = f) }));

const edge = { id: "edge", name: "Edge", seen: null, outdated: false };
const firefox = { ...edge, id: "firefox", name: "Firefox" };
const status = (o: Partial<ExtensionStatus> = {}): ExtensionStatus => ({ browsers: [firefox, edge], connected: false, firefox_file: true, folder: "C:/x", ...o });

async function load(s: ExtensionStatus | null) {
  api.status = s;
  vi.resetModules();
  const { extension } = await import("./extension.svelte");
  await extension.start();
  return extension;
}

describe("Hinweis auf die Erweiterung", () => {
  let saved: Record<string, string>;
  beforeEach(() => {
    saved = {};
    vi.stubGlobal("localStorage", { getItem: (k: string) => saved[k] ?? null, setItem: (k: string, v: string) => void (saved[k] = v) });
  });

  it("erscheint bei neuen Nutzern und nach dem Wegklicken nie wieder", async () => {
    const e = await load(status());
    expect(e.hint).toBe(true);
    e.dismiss();
    expect(e.hint).toBe(false);
    expect((await load(status())).hint).toBe(false);
  });

  it("verschwindet, sobald sich die Erweiterung meldet", async () => {
    const e = await load(status());
    api.status = status({ connected: true });
    api.heard();
    await Promise.resolve().then(() => {}).then(() => {}).then(() => {});
    expect(e.hint).toBe(false);
  });

  it("nicht ohne mitgelieferte Datei, passenden Browser oder Antwort", async () => {
    expect((await load(status({ firefox_file: false, folder: null }))).hint).toBe(false);
    expect((await load(status({ browsers: [] }))).hint).toBe(false);
    const e = await load(status({ browsers: [edge], folder: null }));
    expect([e.hint, e.installable(firefox), e.installable(edge)]).toEqual([false, true, false]);
    expect((await load(null)).hint).toBe(false);
  });
});
