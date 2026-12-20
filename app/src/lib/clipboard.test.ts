import { afterEach, describe, expect, it, vi } from "vitest";
import { copyText } from "./clipboard";

afterEach(() => void vi.unstubAllGlobals());

/** Nachgestellte Seite mit verstecktem Textfeld */
function page(works: boolean) {
  const area = { value: "", style: {}, select: vi.fn(), remove: vi.fn() };
  const focus = vi.fn();
  let copied = "";
  vi.stubGlobal("document", {
    activeElement: { focus },
    createElement: () => area,
    body: { append: vi.fn() },
    execCommand: () => ((copied = works ? area.value : ""), works),
  });
  return { area, focus, copied: () => copied };
}

describe("copyText", () => {
  it("nutzt die Zwischenablage des Browsers", async () => {
    const writeText = vi.fn(async () => {});
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    expect(await copyText("a\nb")).toBe(true);
    expect(writeText).toHaveBeenCalledWith("a\nb");
  });
  it("abgelehnt: verstecktes Textfeld, danach ist alles wie vorher", async () => {
    vi.stubGlobal("navigator", { clipboard: { writeText: () => Promise.reject("nein") } });
    const p = page(true);
    expect(await copyText("a")).toBe(true);
    expect(p.copied()).toBe("a");
    expect(p.area.remove).toHaveBeenCalled();
    expect(p.focus).toHaveBeenCalled();
  });
  it("geht beides nicht, sagt sie es", async () => {
    vi.stubGlobal("navigator", {});
    page(false);
    expect(await copyText("a")).toBe(false);
  });
});
