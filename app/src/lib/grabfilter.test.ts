import { describe, expect, it } from "vitest";
import { checkOrder, hidePages, onlyNew } from "./grabfilter";

const page = { kind: "page" as const, done: true };
const open = { kind: "page" as const, done: false };
const file = { kind: "direct" as const, done: true };

describe("hidePages", () => {
  it("blendet Webseiten aus, sobald es echte Downloads gibt", () => {
    expect(hidePages([file, page, page], false)).toBe(true);
  });
  it("noch ungeprüfte Links bleiben verborgen, bis klar ist, was sie sind", () => {
    expect(hidePages([open, page], false)).toBe(true);
  });
  it("gibt es nur Webseiten, werden sie gezeigt", () => {
    expect(hidePages([page, page], false)).toBe(false);
    expect(hidePages([], false)).toBe(false);
  });
  it("auf Wunsch immer sichtbar", () => {
    expect(hidePages([file, page], true)).toBe(false);
  });
});

describe("checkOrder", () => {
  it("prüft wahrscheinliche Downloads zuerst, sonst in alter Reihenfolge", () => {
    const l = [
      { id: 1, kind: "page" as const, name: "FAQ" },
      { id: 2, kind: "hoster" as const, name: null },
      { id: 3, kind: "page" as const, name: "Film.part01.rar" },
      { id: 4, kind: "page" as const, name: "Über uns" },
      { id: 5, kind: "direct" as const, name: "a.zip" },
    ];
    expect(checkOrder(l).map((x) => x.id)).toEqual([2, 3, 5, 1, 4]);
  });
});

describe("onlyNew", () => {
  const link = (url: string) => ({ url, kind: "direct" as const, host: "h", name: null });
  it("lässt bekannte und doppelte Links weg, leere Pakete auch", () => {
    const links = [link("a"), link("b"), link("a"), link("c")];
    const packages = [
      { name: "P", members: [0, 1, 2] },
      { name: "Q", members: [3] },
    ];
    expect(onlyNew(links, packages, new Set(["c"]))).toEqual([{ name: "P", links: [links[0], links[1]] }]);
  });
});
