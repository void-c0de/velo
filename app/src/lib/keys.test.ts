import { describe, expect, it } from "vitest";
import { keyAction, rowToFold, rowToPick, type Place } from "./keys";

const key = (k: string, mods = {}) => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, ...mods });
const place = (p: Partial<Place> = {}): Place => ({ dialog: false, field: false, button: false, row: null, marked: 1, ...p });
const ctrl = { ctrlKey: true }, shift = { shiftKey: true }, alt = { altKey: true };

describe("keyAction", () => {
  it("wirkt auf die Auswahl", () => {
    const act = (k: string, mods = {}) => keyAction(key(k, mods), place());
    expect(act("Delete")).toBe("remove");
    expect(act("Delete", shift)).toBe("delete");
    expect(act("c", ctrl)).toBe("copy");
    expect(act("Enter")).toBe("activate");
    expect(act("Enter", ctrl)).toBe("folder");
    expect(act(" ")).toBe("toggle");
    expect(act("ArrowUp", alt)).toEqual({ move: "up" });
    expect(act("ArrowDown")).toBe("select");
    expect(act("a", ctrl)).toBe("select");
  });

  it("F2 benennt genau einen um, auch mit dem Fokus auf einem Knopf", () => {
    expect(keyAction(key("F2"), place())).toBe("rename");
    expect(keyAction(key("F2"), place({ button: true }))).toBe("rename");
    expect(keyAction(key("F2"), place({ row: 4, marked: 0 }))).toBe("rename");
    expect(keyAction(key("F2"), place({ marked: 2 }))).toBe("select");
    expect(keyAction(key("F2", ctrl), place())).toBe("select");
    expect(keyAction(key("F2"), place({ field: true }))).toBeNull();
  });

  it("hinter einem Dialog oder Menü passiert nichts", () => {
    for (const e of [key("Delete"), key("Enter"), key(" "), key("ArrowDown"), key("f", ctrl), key(",", ctrl)]) {
      expect(keyAction(e, place({ dialog: true }))).toBeNull();
    }
  });

  it("in einem Feld gelten nur die Sprungtasten", () => {
    const field = place({ field: true });
    for (const e of [key("Delete"), key("Delete", shift), key(" "), key("Enter"), key("c", ctrl), key("a", ctrl), key("ArrowUp", alt), key("Escape")]) {
      expect(keyAction(e, field)).toBeNull();
    }
    expect([key("f", ctrl), key("L", ctrl), key(",", ctrl)].map((e) => keyAction(e, field))).toEqual(["search", "add", "settings"]);
  });

  it("Enter und Leertaste gehören dem Knopf im Fokus, Entf nicht", () => {
    const button = place({ button: true });
    expect(keyAction(key("Enter"), button)).toBe("select");
    expect(keyAction(key("Enter", ctrl), button)).toBe("select");
    expect(keyAction(key(" "), button)).toBe("select");
    expect(keyAction(key("Delete"), button)).toBe("remove");
  });

  it("ohne Auswahl gibt es nichts zu tun", () => {
    for (const e of [key("Delete"), key("Enter"), key(" "), key("c", ctrl)]) expect(keyAction(e, place({ marked: 0 }))).toBe("select");
    // gehört trotzdem Velo, der Browser ginge sonst zur Startseite
    expect(keyAction(key("Home", alt), place({ marked: 0 }))).toEqual({ move: "top" });
  });

  it("Zeile im Fokus, noch nicht ausgewählt: die Leertaste wählt sie nur, der Rest wirkt auf sie", () => {
    const row = place({ row: 4, marked: 0 });
    expect(keyAction(key(" "), row)).toBe("mark");
    expect(keyAction(key("Enter"), row)).toBe("activate");
    expect(keyAction(key("Delete"), row)).toBe("remove");
    expect(keyAction(key("End", alt), row)).toEqual({ move: "bottom" });
  });
});

describe("Pfeil rechts und links", () => {
  it("klappen auf und zu, auch mit dem Fokus auf einem Knopf", () => {
    expect(keyAction(key("ArrowRight"), place())).toEqual({ fold: "open" });
    expect(keyAction(key("ArrowLeft"), place({ marked: 40 }))).toEqual({ fold: "close" });
    expect(keyAction(key("ArrowLeft"), place({ button: true }))).toEqual({ fold: "close" });
    expect(keyAction(key("ArrowRight"), place({ row: -1, marked: 0 }))).toEqual({ fold: "open" });
  });
  it("mit Zusatztaste, im Feld oder ohne Auswahl nicht", () => {
    for (const mods of [ctrl, shift, alt]) expect(keyAction(key("ArrowRight", mods), place())).toBe("select");
    expect(keyAction(key("ArrowRight"), place({ marked: 0 }))).toBe("select");
    expect(keyAction(key("ArrowRight"), place({ field: true }))).toBeNull();
  });
});

describe("rowToPick", () => {
  const marked = new Set([3]);
  it("der sichtbare Rahmen zählt, auch auf einem Knopf der Zeile", () => {
    expect(rowToPick({ id: 4, self: true }, 4, marked)).toBe(4);
    expect(rowToPick({ id: 4, self: false }, 4, marked)).toBe(4);
  });
  it("mit der Maus angeklickte Knöpfe ändern die Auswahl nicht", () => {
    expect(rowToPick({ id: 4, self: false }, null, marked)).toBeNull();
    expect(rowToPick({ id: 4, self: true }, null, marked)).toBeNull();
    expect(rowToPick({ id: 4, self: false }, null, new Set())).toBeNull();
  });
  it("ist nichts markiert, zählt die Zeile im Fokus", () => {
    expect(rowToPick({ id: 4, self: true }, null, new Set())).toBe(4);
  });
  it("Markiertes bleibt, wie es ist", () => {
    expect(rowToPick({ id: 3, self: true }, 3, marked)).toBeNull();
    expect(rowToPick(null, 4, marked)).toBeNull();
  });
});

describe("rowToFold", () => {
  it("die Zeile im Fokus geht vor, auch wenn sie markiert ist", () => {
    expect(rowToFold({ id: -1, self: true }, -1, 5)).toBe(-1);
    expect(rowToFold({ id: -1, self: true }, null, 5)).toBe(-1);
    expect(rowToFold({ id: -1, self: false }, -1, 5)).toBe(-1);
  });
  it("nach einem Mausklick auf einen Knopf und ohne Fokus gilt die Auswahl", () => {
    expect(rowToFold({ id: -1, self: false }, null, 5)).toBe(5);
    expect(rowToFold(null, null, 5)).toBe(5);
  });
});
