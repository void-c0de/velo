import { describe, expect, it } from "vitest";
import { emptyMenu, menuFor, menuPosition, type MenuContext } from "./menu";
import type { Item } from "./types";

const it_ = (state: Item["state"], x: Partial<Item> = {}): Item => ({
  id: 1, url: "https://x.test/1", filename: "a.mkv", path: "C:/a.mkv", size: 100, done: state === "done" ? 100 : 50, state,
  error: null, resumable: true, category: null, created_at: 0, ...x,
});
const ctx = (x: Partial<MenuContext> = {}): MenuContext => ({ moves: [], archive: null, busy: false, starting: false, moving: false, missing: false, ...x });
const ids = (items: Item[], x: Partial<MenuContext> = {}) => menuFor(items, ctx(x)).map((g) => g.map((e) => e.id));
const labels = (items: Item[], x: Partial<MenuContext> = {}) => menuFor(items, ctx(x)).flat().map((e) => e.label);

describe("menuFor: ein Eintrag", () => {
  it("fertig", () => {
    expect(ids([it_("done")])).toEqual([["open", "folder"], ["reload"], ["relocate", "rename"], ["copy", "remove", "delete"]]);
  });
  it("fertiges Archiv", () => {
    expect(ids([it_("done", { filename: "a.zip" })])[0]).toEqual(["open", "folder", "extract"]);
    expect(ids([it_("paused", { filename: "a.zip" })])[0]).toEqual(["folder"]);
  });
  it("läuft", () => {
    expect(ids([it_("running")])).toEqual([["folder"], ["pause", "reload"], ["relocate", "rename"], ["copy", "remove", "delete"]]);
  });
  it("wartet: „Jetzt starten“ nicht in der Wartezeit des Hosters oder wenn es schon startet", () => {
    expect(ids([it_("queued")], { moves: ["top", "up"] })).toEqual([["folder"], ["start", "pause", "reload"], ["relocate", "rename"], ["top", "up"], ["copy", "remove", "delete"]]);
    expect(ids([it_("queued", { retry_at: Date.now() / 1000 + 60 })])[1]).toEqual(["pause", "reload"]);
    expect(ids([it_("queued")], { starting: true })[1]).toEqual(["pause", "reload"]);
  });
  it("pausiert und fehlgeschlagen", () => {
    expect(labels([it_("paused")])).toContain("Fortsetzen");
    expect(labels([it_("failed")])).toContain("Erneut versuchen");
  });
  it("neu laden geht in jedem Zustand, mit Rückfrage bei Geladenem", () => {
    expect(ids([it_("failed")])[1]).toEqual(["resume", "reload"]);
    expect(labels([it_("failed")])).toContain("Neu laden …");
    expect(ids([it_("failed", { done: 0 })])[1]).toEqual(["resume", "reload"]);
    expect(labels([it_("failed", { done: 0 })])).toContain("Neu laden");
    expect(ids([it_("paused")])[1]).toEqual(["resume", "reload"]);
    expect(ids([it_("failed"), it_("paused")])[0]).toEqual(["resume", "reload"]);
    expect(ids([it_("failed")], { busy: true })).toEqual([["folder"], ["relocate", "rename"], ["copy", "remove", "delete"]]);
  });
  it("ohne geladene Daten gibt es keine Datei zu löschen", () => {
    expect(ids([it_("queued", { done: 0 })]).at(-1)).toEqual(["copy", "remove"]);
  });
  it("Archivteil: der Text kommt fertig an", () => {
    const menu = menuFor([it_("queued")], ctx({ moves: ["down"], archive: "Ganzes Archiv auswählen (24 Teile)" }));
    expect(menu[3].map((e) => [e.id, e.label])).toEqual([["down", "Nach unten"], ["archive", "Ganzes Archiv auswählen (24 Teile)"]]);
  });
  it("„Neu laden“ mit Punkten nur, wenn es nachfragt", () => {
    expect(labels([it_("done")])).toContain("Neu laden");
    expect(labels([it_("failed", { done: 0 })])).toContain("Neu laden");
    for (const state of ["running", "paused", "failed"] as const) expect(labels([it_(state)])).toContain("Neu laden …");
  });
  it("läuft gerade ein Befehl, fehlen Starten und Pausieren", () => {
    expect(ids([it_("queued")], { busy: true })).toEqual([["folder"], ["relocate", "rename"], ["copy", "remove", "delete"]]);
  });
});

describe("menuFor: Dateien", () => {
  it("verschwundene Datei: neu laden statt öffnen", () => {
    expect(ids([it_("done", { filename: "a.zip" })], { missing: true })).toEqual([["folder"], ["reload"], ["copy", "remove", "delete"]]);
  });
  it("solange etwas umzieht, lässt es sich nur abbrechen", () => {
    expect(ids([it_("done")], { moving: true })[2]).toEqual(["stopmove"]);
    expect(ids([it_("done"), it_("paused")], { moving: true })[1]).toEqual(["stopmove"]);
  });
});

describe("menuFor: mehrere", () => {
  it("gemischt: Pausieren und Fortsetzen, nichts für einzelne", () => {
    const list = [it_("running"), it_("queued"), it_("paused"), it_("failed"), it_("done", { filename: "a.zip" })];
    expect(ids(list, { moves: ["top"] })).toEqual([["pause", "resume", "reload"], ["relocate"], ["top"], ["copy", "remove", "delete"]]);
    expect(labels(list)).toContain("Fortsetzen");
    expect(labels(list)).toContain("5 Links kopieren");
    expect(labels(list)).toContain("Dateien löschen …");
  });
  it("nur Gescheiterte: erneut versuchen", () => {
    expect(labels([it_("failed"), it_("failed")])).toContain("Erneut versuchen");
  });
  it("nur Fertige", () => {
    expect(ids([it_("done"), it_("done")])).toEqual([["reload"], ["relocate"], ["copy", "remove", "delete"]]);
  });
});

describe("menuFor: Paket", () => {
  const part = (state: Item["state"]) => it_(state, { filename: "a.part1.rar" });
  it("Aufklappen, Ordner und die Befehle für alle Teile", () => {
    const list = [part("done"), part("running")];
    expect(ids(list, { pack: { open: false, ready: false } })).toEqual([["fold", "folder"], ["pause", "reload"], ["relocate"], ["copy", "remove", "delete"]]);
    expect(menuFor(list, ctx({ pack: { open: false, ready: false } }))[0][0]).toEqual({ id: "fold", label: "Aufklappen", keys: "→" });
    expect(menuFor(list, ctx({ pack: { open: true, ready: false } }))[0][0]).toEqual({ id: "fold", label: "Zuklappen", keys: "←" });
  });
  it("Entpacken, wenn alle Teile da sind", () => {
    expect(ids([part("done"), part("done")], { pack: { open: false, ready: true } })[0]).toEqual(["fold", "folder", "extract"]);
  });
  it("auch mit nur einem sichtbaren Teil weder Öffnen noch Umbenennen", () => {
    expect(ids([part("done")], { pack: { open: false, ready: false } })).toEqual([["fold", "folder"], ["reload"], ["relocate"], ["copy", "remove", "delete"]]);
  });
  it("ein sichtbarer Teil: Einzahl", () => {
    const labels = menuFor([part("done")], ctx({ pack: { open: false, ready: false } })).at(-1)!.map((e) => e.label);
    expect(labels).toEqual(["Link kopieren", "Aus Liste entfernen", "Datei löschen …"]);
  });
});

describe("emptyMenu", () => {
  it("leere Fläche", () => {
    expect(emptyMenu(3).flat().map((e) => e.id)).toEqual(["all", "downloads"]);
    expect(emptyMenu(0).flat().map((e) => e.id)).toEqual(["downloads"]);
  });
});

describe("menuPosition", () => {
  const size = { w: 200, h: 300 }, view = { w: 1000, h: 800 };
  it("am Zeiger, am Rand umgeklappt", () => {
    expect(menuPosition({ x: 100, y: 100 }, size, view)).toEqual({ x: 100, y: 100 });
    expect(menuPosition({ x: 950, y: 100 }, size, view)).toEqual({ x: 750, y: 100 });
    expect(menuPosition({ x: 100, y: 700 }, size, view)).toEqual({ x: 100, y: 400 });
  });
  it("passt es nirgends, bleibt es im Fenster", () => {
    expect(menuPosition({ x: 100, y: 200 }, size, { w: 1000, h: 400 })).toEqual({ x: 100, y: 92 });
    expect(menuPosition({ x: 100, y: 200 }, { w: 200, h: 500 }, { w: 1000, h: 400 })).toEqual({ x: 100, y: 8 });
    expect(menuPosition({ x: 0, y: 0 }, size, view)).toEqual({ x: 8, y: 8 });
  });
});
