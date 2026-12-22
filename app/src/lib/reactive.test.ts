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

it("Pakete: neue Bytes rechnen die Liste nicht neu", async () => {
  // 100 Pakete mit 50 Teilen
  dl.items = Array.from({ length: 5000 }, (_, i) => item(i + 1, { filename: `f${Math.floor(i / 50)}.part${(i % 50) + 1}.rar`, state: i ? "queued" : "running" }));
  if (!dl.grouping) dl.toggleGrouping();
  const visible = await watch(() => dl.visible);
  const rows = await watch(() => dl.rows);
  const unfinished = await watch(() => dl.unfinishedPacks);
  expect(dl.rows).toHaveLength(100);
  const bytes = () => dl.items.slice(0, 200).forEach((i) => (i.done += 10));
  expect([rows.after(bytes), visible.after(bytes), unfinished.after(bytes)]).toEqual([0, 0, 0]);
  expect(rows.after(() => (dl.items[0].size = 7))).toBe(0);
  const first = dl.rows[0].id;
  expect(rows.after(() => dl.toggleFold(first))).toBe(1);
  expect(dl.rows).toHaveLength(150);
  // Auf- und Zuklappen sortiert die Einträge nicht neu
  expect(visible.after(() => dl.toggleFold(first))).toBe(0);
  expect(dl.rows).toHaveLength(100);
  expect(rows.after(() => (dl.items[0].state = "done"))).toBe(1);
  for (const w of [visible, rows, unfinished]) w.stop();
  dl.toggleGrouping();
});
