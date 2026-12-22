// Zeichnet Liste und Detailfeld mit Paketen. Ohne Browser, deshalb nur das fertige HTML.
import { render } from "svelte/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import DetailPanel from "./components/DetailPanel.svelte";
import DownloadList from "./components/DownloadList.svelte";
import { dl } from "./downloads.svelte";
import { i18n } from "./i18n.svelte";
import type { Item } from "./types";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: async () => null }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));

const part = (n: number, state: Item["state"], x: Partial<Item> = {}): Item => ({
  id: n, url: "", filename: `Film.part${n}.rar`, path: `D:\\Filme\\Film.part${n}.rar`, size: 100, done: state === "done" ? 100 : 0, state,
  error: null, resumable: true, category: null, created_at: 0, position: n, ...x,
});
/** HTML ohne die Marken von Svelte */
const html = (c: typeof DownloadList | typeof DetailPanel) => render(c as typeof DownloadList).body.replace(/<!--.*?-->/gs, "");
const text = (h: string) => h.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ");
const rowIds = (h: string) => [...h.matchAll(/data-id="(-?\d+)"/g)].map((m) => +m[1]);
/** Anfangsmarke der Zeile */
const tag = (h: string, id: number) => h.match(new RegExp(`<div[^>]*data-id="${id}"[^>]*>`))![0];

describe("Paketzeile", () => {
  let id = 0;
  beforeEach(() => {
    dl.items = [part(1, "done"), part(2, "running"), part(3, "failed", { error: "Fehler im Test" }), part(4, "queued", { filename: "x.bin", path: "D:\\x.bin" })];
    if (!dl.grouping) dl.toggleGrouping();
    id = dl.rows.find((r) => r.pack)!.id;
  });
  afterEach(() => {
    dl.selected = null;
    dl.query = "";
    const row = dl.rows.find((r) => r.id === id);
    if (row?.pack && row.open) dl.toggleFold(id);
    i18n.lang = "de";
  });

  it("zugeklappt: eine Zeile mit Stand, Fehler und Knöpfen", () => {
    const h = html(DownloadList);
    expect(rowIds(h)).toEqual([id, 4]);
    expect(tag(h, id)).toContain('aria-expanded="false"');
    expect(tag(h, 4)).not.toContain("aria-expanded");
    expect(tag(h, id)).toContain("row running");
    for (const s of ["Film.rar", "Fehler bei 1 Teil", "1 von 3 fertig"]) expect(text(h)).toContain(s);
    for (const label of ["Teile anzeigen", "Pausieren", "Erneut versuchen", "Im Ordner zeigen", "Entfernen"]) expect(h).toContain(`aria-label="${label}"`);
  });

  it("abgelaufene Links: Zeile und Detailfeld sagen, wie es weitergeht", () => {
    const click = "Der Link ist abgelaufen. Mit „Fortsetzen“ öffnet Velo die Seite, dort klickst du den Download noch einmal an.";
    dl.items = [part(1, "done"), part(2, "paused", { error: click }), part(3, "paused", { error: click })];
    const row = text(html(DownloadList));
    expect(row).toContain(`1 von 3 fertig · ${click}`);
    expect(row).toContain("2 Teile brauchen einen neuen Link");
    dl.click(id);
    const panel = text(html(DetailPanel));
    expect(panel).toContain("2 Teile brauchen einen neuen Link");
    expect(panel.split(click)).toHaveLength(2);
    // Lädt daneben noch etwas, bleibt der Hinweis
    dl.items = [part(1, "running"), part(2, "paused", { error: click }), part(3, "failed", { error: "Fehler im Test" })];
    expect(text(html(DownloadList))).toContain("Fehler bei 1 Teil · 1 Teil braucht einen neuen Link");
    expect(html(DownloadList)).toContain(`title="Fehler im Test\n${click}"`);
  });

  it("wer auf einen frischen Link wartet, hat einen Pausenknopf", () => {
    const waits = "Der Link ist abgelaufen. Velo wartet auf einen frischen aus dem Browser.";
    dl.items = [part(7, "paused", { error: waits, filename: "y.bin" })];
    expect(html(DownloadList)).toContain('aria-label="Pausieren"');
    dl.click(7);
    expect(text(html(DetailPanel))).toContain("Pausieren");
    dl.items = [part(7, "paused", { filename: "y.bin" })];
    expect(html(DownloadList)).not.toContain('aria-label="Pausieren"');
  });

  it("aufgeklappt: die Teile stehen eingerückt darunter", () => {
    dl.toggleFold(id);
    const h = html(DownloadList);
    expect(rowIds(h)).toEqual([id, 2, 3, 1, 4]);
    expect(tag(h, id)).toContain('aria-expanded="true"');
    expect(h).toContain('aria-label="Teile ausblenden"');
    expect(h.match(/class="slot[^"]* child/g)).toHaveLength(3);
  });

  it("Auswahl: ganz, teilweise, gar nicht", () => {
    const pressed = () => tag(html(DownloadList), id).match(/aria-pressed="(\w+)"/)![1];
    expect(pressed()).toBe("false");
    dl.click(id);
    expect(pressed()).toBe("true");
    dl.toggleFold(id);
    dl.click(2);
    expect(pressed()).toBe("mixed");
  });

  it("Suche trifft einen Teil: Das Paket sagt, wie viele fehlen", () => {
    dl.query = "part1";
    expect(text(html(DownloadList))).toContain("1 von 3 Teilen sichtbar");
  });

  it("Tausende Teile: nur die sichtbaren Zeilen werden gezeichnet", () => {
    dl.items = Array.from({ length: 5000 }, (_, i) => part(i + 1, "queued"));
    expect(rowIds(html(DownloadList))).toEqual([id]);
    dl.toggleFold(id);
    const h = html(DownloadList);
    expect(rowIds(h).length).toBeLessThan(30);
    expect(h.replaceAll(" ", "")).toContain(`height:${5001 * 72}px`);
  });

  it("Ziehen: Das Paket hebt sich als Ganzes ab, ein einzelner Teil nur für sich", async () => {
    const lifted = () => [...html(DownloadList).matchAll(/class="slot([^"]*)"[^>]*>\s*<div[^>]*data-id="(-?\d+)"/g)].filter((m) => m[1].includes("lifted")).map((m) => +m[2]);
    dl.items = [part(1, "done"), part(2, "queued"), part(3, "queued"), part(4, "queued", { filename: "x.bin" })];
    dl.toggleFold(id);
    expect(dl.startDrag(id)).toBe(true);
    expect(lifted()).toEqual([id, 2, 3]);
    expect(html(DownloadList)).toContain("2 Downloads");
    await dl.endDrag();
    dl.click(2);
    expect(dl.startDrag(2)).toBe(true);
    expect(lifted()).toEqual([2]);
    await dl.endDrag();
  });

  it("Detailfeld: Gesamtwerte, Ordner und die Fehler beim Namen", () => {
    dl.click(id);
    const t = text(html(DetailPanel));
    for (const s of ["Film.rar", "Lädt", "100 B von 300 B", "Film.part3.rar", "Fehler im Test", "D:\\Filme "]) expect(t).toContain(s);
    expect(t).not.toContain("Segmente");
    dl.toggleFold(id);
    dl.click(2);
    expect(text(html(DetailPanel))).toContain("Segmente");
  });

  it("Detailfeld: Entpacken erst, wenn alle Teile da sind", () => {
    dl.click(id);
    expect(text(html(DetailPanel))).not.toContain("Entpacken");
    for (const it of dl.items) it.state = "done";
    expect(text(html(DetailPanel))).toContain("Entpacken");
  });

  it("englisch", () => {
    i18n.lang = "en";
    const t = text(html(DownloadList));
    expect(t).toContain("1 part failed");
    expect(t).toContain("1 of 3 finished");
  });

  it("ausgeschaltet: jede Datei eine eigene Zeile", () => {
    dl.toggleGrouping();
    expect(rowIds(html(DownloadList))).toEqual([2, 3, 4, 1]);
    dl.toggleGrouping();
  });
});
