// Reagiert die Oberfläche wirklich? Läuft gegen die Client-Fassung von Svelte.
import { beforeAll, expect, it, vi } from "vitest";
import { loadClient, watch } from "./testing/client";
import type { Item } from "./types";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: async () => null }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

type Dl = typeof import("./downloads.svelte").dl;
let dl: Dl;
const item = (id: number, x: Partial<Item> = {}): Item => ({
  id, url: "", filename: `${id}.bin`, path: "", size: 100, done: 0, state: "queued",
  error: null, resumable: true, category: null, created_at: 0, position: id, ...x,
});

beforeAll(async () => {
  dl = (await loadClient<{ dl: Dl }>("./downloads.svelte")).dl;
});

it("Liste, Zustand und Suche", async () => {
  const w = await watch(() => dl.visible.length);
  expect(w.after(() => (dl.items = [item(1), item(2)]))).toBe(1);
  expect(w.after(() => (dl.filter = "active"))).toBe(1);
  expect(w.after(() => (dl.items[0].state = "running"))).toBe(1);
  expect(dl.visible.map((i) => i.id)).toEqual([1]);
  expect(w.after(() => (dl.filter = "all"))).toBe(1);
  expect(w.after(() => (dl.query = "2.bin"))).toBe(1);
  w.stop();
  dl.query = "";
});

it("Platz nach Ablauf eines Termins", async () => {
  dl.items = [item(1, { scheduled_at: 100 })];
  dl.clock = 50;
  const w = await watch(() => dl.places.size);
  expect(dl.places.size).toBe(0);
  expect(w.after(() => (dl.clock = 150))).toBe(1);
  expect(dl.places.get(1)).toBe(1);
  w.stop();
});

it("Markierung und Menü", async () => {
  dl.items = [item(1), item(2)];
  const row = await watch(() => dl.marked.has(2));
  const bar = await watch(() => dl.multi);
  const menu = await watch(() => dl.menu);
  expect(row.after(() => dl.click(2))).toBe(1);
  expect(bar.after(() => dl.selectAll())).toBe(1);
  expect(menu.after(() => dl.openMenu({ x: 0, y: 0 }, 1))).toBe(1);
  for (const w of [row, bar, menu]) w.stop();
  dl.menu = null;
});
