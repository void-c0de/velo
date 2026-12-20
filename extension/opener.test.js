// Pop-ups in Tabs von Velo (opener.js laeuft im Kontext der Seite).
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

let real, asked, doc;
beforeEach(async () => {
  real = vi.fn(() => "echt");
  asked = [];
  doc = new EventTarget();
  doc.addEventListener("velo-open", (e) => asked.push(e.detail));
  vi.stubGlobal("window", { open: real });
  vi.stubGlobal("document", doc);
  vi.stubGlobal("location", { href: "https://h.example/datei" });
  vi.stubGlobal("navigator", { userActivation: { isActive: false } });
  vi.resetModules();
  await import("./opener.js");
});
afterEach(() => vi.unstubAllGlobals());

describe("window.open in Tabs von Velo", () => {
  it("öffnet nichts, sondern meldet die Adresse", () => {
    window.open("/get/1");
    window.open("").location.href = "https://cdn.example/2";
    expect(asked).toEqual(["https://h.example/get/1", "https://cdn.example/2"]);
    expect(real).not.toHaveBeenCalled();
  });
  it("Auftrag vorbei: Pop-ups gehen wieder wie gewohnt", () => {
    doc.dispatchEvent(new Event("velo-close"));
    expect(window.open("/x", "_blank")).toBe("echt");
    expect(real).toHaveBeenCalledWith("/x", "_blank");
    expect(asked).toEqual([]);
  });
  it("muss der Nutzer selbst klicken, gelten seine echten Klicks", () => {
    navigator.userActivation.isActive = true;
    window.open("/vorher");
    doc.dispatchEvent(new Event("velo-manual"));
    expect(window.open("/x", "_blank")).toBe("echt");
    navigator.userActivation.isActive = false;
    window.open("/skript");
    expect(asked).toEqual(["https://h.example/vorher", "https://h.example/skript"]);
  });
});
