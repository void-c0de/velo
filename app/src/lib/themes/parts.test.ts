import { describe, expect, it } from "vitest";
import { BLOCKS } from "./blocks";
import { PARTS, partOf, type Node } from "./parts";

/** Elemente von außen nach innen, wie „nav > button.active“. Kann nur, was die Selektoren in PARTS brauchen. */
function dom(path: string): Node {
  let parent: Node | null = null;
  for (const text of path.split(" > ")) {
    const above: Node | null = parent;
    parent = { parentElement: above, matches: (selector) => split(selector).some((s) => hits(text, above, s)) };
  }
  return parent!;
}
const split = (s: string) => s.split(/,\s*(?![^(]*\))/);
function hits(text: string, above: Node | null, selector: string): boolean {
  const steps = selector.split(" > ");
  const own = steps.pop()!;
  if (steps.length && !above?.matches(steps.join(" > "))) return false;
  const [, tag, rest] = /^([a-z]*)(.*)$/.exec(own)!;
  const parts = rest.match(/\.[\w-]+|\[[^\]]+\]/g) ?? [];
  if (parts.join("") !== rest) throw new Error(`Der Test kennt den Selektor nicht: ${selector}`);
  return (!tag || text.split(/[.[]/)[0] === tag) && parts.every((p) => (p[0] === "." ? text.replace(/\[.*/, "").split(".").slice(1).includes(p.slice(1)) : text.includes(p)));
}
const block = (path: string) => partOf(dom(path))?.part.block;

describe("Teil antippen: Element → Baustein", () => {
  it.each([
    ["header > form.add > button.go > span", "primary"],
    ["aside > div.buttons > button.btn.primary > svg", "primary"],
    ["header > form.add > button.btn.plan", "button"],
    ["main > div.actionbar > button > svg", "button"],
    ["div.sort > button.toggle", "button"],
    ["div.row > div.actions > button.icon-btn > svg", "tool"],
    ["div.row > button.fold", "tool"],
    ["main > header > form.add > input", "field"],
    ["main > header > label.search > input", "field"],
    ["main > header > div.meter > div.speed", "field"],
    ["main > header > div.meter > div.graph > div.wrap > canvas", "graph"],
    ["aside > div.graph > div.wrap", "graph"],
    ["div.row > div.main > div.bar.running > div.fill", "bar"],
    ["div.list > div.slot > div.row > div.main > div.sub", "row"],
    ["div.row > div.fi > svg", "fileicon"],
    ["nav > button.active > span.label", "nav"],
    ["header.titlebar > div.controls > button.close", "controls"],
    ["div.menu > button", "popup"],
    ["div.card[role=\"dialog\"] > label.check > input[type=\"checkbox\"]", "toggle"],
    ["div.shell > header.titlebar > div.brand", "scene"],
    ["div.shell > div.content > main > div.list", "scene"],
    ["html", "scene"],
  ])("%s ist %s", (path, want) => expect(block(path)).toBe(want));

  it("nimmt immer das innerste Teil", () => {
    expect(block("div.row > div.menu > button.icon-btn")).toBe("tool");
    expect(block("div.row > div.main > button.btn")).toBe("button");
  });

  it("gibt das ganze Teil zurück, nicht das getroffene Stück", () => {
    const icon = dom("div.controls > button.close > svg");
    expect(partOf(icon)!.el).toBe(icon.parentElement!.parentElement);
  });

  it("lässt die Leiste in Ruhe", () => {
    expect(partOf(dom("div.studio[data-pick-ignore] > div > button.btn"))).toBeNull();
  });

  it("nennt nur Bausteine, die es gibt, jeden mit Namen", () => {
    for (const p of PARTS) {
      expect(BLOCKS).toHaveProperty(p.block);
      expect(p.label).not.toBe("");
    }
  });
});
