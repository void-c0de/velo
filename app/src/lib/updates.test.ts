import { beforeEach, describe, expect, it, vi } from "vitest";
import { Updates } from "./updates.svelte";

const api = vi.hoisted(() => ({ answer: (): unknown => null, calls: [] as string[] }));
vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string) => {
    api.calls.push(cmd);
    return api.answer();
  },
}));

const found = (available: string | null) => () => ({ current: "1.0.0", available });
const refuse = (text: string) => () => Promise.reject(text);
const OFFLINE = "Die gewählte Netzwerkschnittstelle ist nicht verbunden. Updates sind so lange gesperrt.";
const MINUTE = 60_000;

beforeEach(() => {
  vi.useFakeTimers();
  api.calls.length = 0;
});

describe("Automatische Suche nach Updates", () => {
  it("schweigt ohne VPN und versucht es bald wieder", async () => {
    const updates = new Updates();
    const announce = vi.fn();
    api.answer = refuse(OFFLINE);
    updates.start(announce);
    updates.start(announce);
    await vi.advanceTimersByTimeAsync(0);
    expect(api.calls).toHaveLength(1);
    expect(updates.error).toBe("");
    expect(announce).not.toHaveBeenCalled();

    api.answer = found("1.1.0");
    await vi.advanceTimersByTimeAsync(15 * MINUTE);
    expect(api.calls).toHaveLength(2);
    expect(announce.mock.calls).toEqual([["1.1.0"]]);
  });

  it("sucht nach einem Erfolg erst in sechs Stunden wieder und meldet jede Version einmal", async () => {
    const updates = new Updates();
    const announce = vi.fn();
    api.answer = found("1.1.0");
    updates.start(announce);
    await vi.advanceTimersByTimeAsync(5 * 60 * MINUTE);
    expect(api.calls).toHaveLength(1);
    await vi.advanceTimersByTimeAsync(60 * MINUTE);
    expect(api.calls).toHaveLength(2);
    expect(announce).toHaveBeenCalledTimes(1);
  });

  it("ein Fehlschlag nimmt ein schon gefundenes Update nicht zurück", async () => {
    const updates = new Updates();
    api.answer = found("1.1.0");
    updates.start(() => {});
    await vi.advanceTimersByTimeAsync(0);
    api.answer = refuse(OFFLINE);
    await vi.advanceTimersByTimeAsync(6 * 60 * MINUTE);
    expect(api.calls).toHaveLength(2);
    expect(updates.status?.available).toBe("1.1.0");
    expect(updates.error).toBe("");
  });
});

describe("Suche von Hand", () => {
  it("zeigt, warum sie nicht geht", async () => {
    const updates = new Updates();
    api.answer = refuse(OFFLINE);
    await updates.check();
    expect(updates.error).toBe(OFFLINE);
    expect(updates.phase).toBe("idle");
    api.answer = found(null);
    await updates.check();
    expect(updates.error).toBe("");
    expect(updates.status?.current).toBe("1.0.0");
  });
});
