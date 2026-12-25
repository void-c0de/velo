import { afterEach, describe, expect, it, vi } from "vitest";
import { dialogOpen, freshClick, inField, inPanel, isReload, isTyping, menu, menuStep, nativeDialogOpen, onButton } from "./focus";

afterEach(() => void vi.unstubAllGlobals());

const on = (tagName: string, type = "", isContentEditable = false) => ({ target: { tagName, type, isContentEditable } }) as unknown as Event;

describe("isTyping entscheidet, wem Strg+V gehört", () => {
  it("echte Textfelder behalten es", () => {
    for (const type of ["text", "password", "search", "number", "datetime-local"]) expect(isTyping(on("INPUT", type))).toBe(true);
    expect(isTyping(on("TEXTAREA", "textarea"))).toBe(true);
    expect(isTyping(on("SPAN", "", true))).toBe(true);
  });
  it("Kästchen, Regler, Knöpfe und Auswahlfelder nicht", () => {
    for (const type of ["checkbox", "radio", "range", "button", "submit", "file", "color"]) expect(isTyping(on("INPUT", type))).toBe(false);
    expect(isTyping(on("SELECT", "select-one"))).toBe(false);
    expect(isTyping(on("BUTTON", "submit"))).toBe(false);
  });
  it("Zeile, Seite und Fenster auch nicht", () => {
    expect(isTyping(on("DIV"))).toBe(false);
    expect(isTyping(on("BODY"))).toBe(false);
    expect(isTyping({ target: {} } as unknown as Event)).toBe(false);
    expect(isTyping({ target: null } as unknown as Event)).toBe(false);
  });
});

describe("menuStep", () => {
  it("wandert im Kreis, Pos1 und Ende springen", () => {
    expect(menuStep("ArrowDown", 0, 3)).toBe(1);
    expect(menuStep("ArrowDown", 2, 3)).toBe(0);
    expect(menuStep("ArrowUp", 0, 3)).toBe(2);
    expect(menuStep("ArrowUp", -1, 3)).toBe(2);
    expect(menuStep("ArrowDown", -1, 3)).toBe(0);
    expect(menuStep("Home", 2, 3)).toBe(0);
    expect(menuStep("End", 0, 3)).toBe(2);
    expect(menuStep("a", 0, 3)).toBeNull();
    expect(menuStep("ArrowDown", 0, 0)).toBeNull();
  });
});

describe("isReload", () => {
  const key = (k: string, ctrlKey = false) => ({ key: k, ctrlKey });
  it("F5 und Strg+R, auch mit Umschalt", () => {
    expect([key("F5"), key("F5", true), key("r", true), key("R", true)].map(isReload)).toEqual([true, true, true, true]);
    expect([key("r"), key("F6"), key("e", true)].map(isReload)).toEqual([false, false, false]);
  });
});

describe("Offene Dialoge und Menüs", () => {
  /** Nachgestellte Seite: enthält nur, was auf diesen Selektor passt */
  const page = (selector: string) =>
    vi.stubGlobal("document", { querySelector: (q: string) => (q.split(",").map((s) => s.trim()).includes(selector) ? {} : null) });

  it("sperren die Tasten der Liste, auch ein Menü", () => {
    for (const s of ["dialog[open]", '[role="dialog"]', '[role="menu"]']) {
      page(s);
      expect(dialogOpen()).toBe(true);
      expect(nativeDialogOpen()).toBe(s === "dialog[open]");
    }
    page(".row");
    expect(dialogOpen()).toBe(false);
  });
});

describe("inField und onButton", () => {
  class El {
    constructor(public tag: string) {}
    closest = (q: string) => (q.split(",").map((s) => s.trim()).includes(this.tag) ? this : null);
  }
  const at = (tag: string) => ({ target: new El(tag) }) as unknown as Event;

  it("erkennen Felder und Knöpfe", () => {
    vi.stubGlobal("Element", El);
    for (const tag of ["input", "textarea", "select", "[contenteditable]"]) expect([inField(at(tag)), onButton(at(tag))]).toEqual([true, false]);
    for (const tag of ["button", "a"]) expect([inField(at(tag)), onButton(at(tag))]).toEqual([false, true]);
    expect([inField(at("div")), inField({ target: null } as unknown as Event)]).toEqual([false, false]);
  });
});

describe("inPanel", () => {
  it("erkennt die Leiste „Aussehen“, dort trifft Entf keinen Download", () => {
    class El {
      constructor(public inside: string) {}
      closest = (q: string) => (q === this.inside ? this : null);
    }
    vi.stubGlobal("Element", El);
    const at = (inside: string) => ({ target: new El(inside) }) as unknown as Event;
    expect([inPanel(at("[data-pick-ignore]")), inPanel(at("div"))]).toEqual([true, false]);
  });
});

describe("menu", () => {
  /** Nachgestelltes Menü mit drei Einträgen */
  function open() {
    const doc = { activeElement: null as unknown, body: {} };
    vi.stubGlobal("document", doc);
    const thing = () => {
      const e = { isConnected: true, focus: () => void (doc.activeElement = e) };
      return e;
    };
    const row = thing();
    row.focus();
    const entries = [thing(), thing(), thing()];
    let onKey!: (e: unknown) => void;
    const node = {
      querySelectorAll: () => entries, querySelector: () => null, contains: (e: unknown) => entries.includes(e as never),
      addEventListener: (_: string, f: typeof onKey) => (onKey = f), removeEventListener: () => {},
    };
    const close = vi.fn();
    const m = menu(node as unknown as HTMLElement, close);
    const press = (key: string, ctrlKey = false, more = {}) => {
      const e = { ...more, key, ctrlKey, stopPropagation: vi.fn(), preventDefault: vi.fn() };
      onKey(e);
      return e;
    };
    return { doc, row, entries, close, press, m };
  }

  it("Pfeile wandern, keine Taste kommt bei der Liste an", () => {
    const { doc, entries, press, close } = open();
    expect(doc.activeElement).toBe(entries[0]);
    press("ArrowUp");
    expect(doc.activeElement).toBe(entries[2]);
    for (const key of ["Delete", "ArrowDown", " "]) expect(press(key).stopPropagation).toHaveBeenCalled();
    expect(close).not.toHaveBeenCalled();
  });

  it("ein Textfeld im Menü behält seine Tasten, Pfeile führen weiter hinaus", () => {
    const { press, close, doc, entries } = open();
    const field = { target: { tagName: "INPUT", type: "text" } };
    for (const key of ["Home", "End", "3"]) {
      const e = press(key, false, field);
      expect(e.preventDefault).not.toHaveBeenCalled();
      expect(e.stopPropagation).toHaveBeenCalled();
    }
    expect(press("a", true, field).preventDefault).not.toHaveBeenCalled();
    expect(doc.activeElement).toBe(entries[0]);
    press("ArrowDown", false, field);
    expect(doc.activeElement).toBe(entries[1]);
    press("Escape", false, field);
    expect(close).toHaveBeenCalledTimes(1);
  });

  it("Esc und Tab schließen, der Fokus geht zurück, außer jemand hat woanders hingeklickt", () => {
    const { doc, row, press, close, m } = open();
    press("Escape");
    press("Tab");
    expect(close).toHaveBeenCalledTimes(2);
    m.destroy();
    expect(doc.activeElement).toBe(row);
    const second = open();
    const other = {};
    second.doc.activeElement = other;
    second.m.destroy();
    expect(second.doc.activeElement).toBe(other);
  });
});

describe("freshClick", () => {
  it("der zweite Klick eines Doppelklicks zählt nicht, die Tastatur immer", () => {
    expect([0, 1, 2, 3].map((detail) => freshClick({ detail }))).toEqual([true, true, false, false]);
  });
  it("kurz nach einem Wechsel der Knöpfe zählt kein Klick mit der Maus", () => {
    expect(freshClick({ detail: 1 }, 399)).toBe(false);
    expect(freshClick({ detail: 1 }, 400)).toBe(true);
    expect(freshClick({ detail: 0 }, 10)).toBe(true);
  });
});
