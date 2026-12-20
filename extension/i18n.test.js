import { readFileSync } from "node:fs";
import { afterEach, describe, expect, it } from "vitest";
import { EN, tr, trm } from "./i18n.js";
import { menuTitle } from "./lib.js";

const read = (f) => readFileSync(new URL(f, import.meta.url), "utf8");
const speak = (lang) => void (globalThis.chrome = { i18n: { getUILanguage: () => lang } });

describe("Sprache der Erweiterung", () => {
  afterEach(() => void delete globalThis.chrome);

  it("kennt jeden Text", () => {
    const used = new Set(["Mit Velo laden"]);
    for (const f of ["./background.js", "./popup.js"]) for (const m of read(f).matchAll(/\btr\("([^"]+)"/g)) used.add(m[1]);
    for (const c of ["selection", "link", "video", "audio", "image", "page"]) used.add(menuTitle([c]));
    const body = read("./popup.html").split("<body>")[1].replace(/<script[\s\S]*?<\/script>/g, "");
    for (const m of body.matchAll(/>([^<>]+)</g)) if (/[a-zäöü]{2}/i.test(m[1]) && m[1].trim() !== "Velo") used.add(m[1].trim());
    for (const m of body.matchAll(/placeholder="([^"]+)"/g)) used.add(m[1]);
    expect([...used].filter((k) => !(k in EN))).toEqual([]);
    expect(Object.keys(EN).filter((k) => !used.has(k))).toEqual([]);
  });

  it("behält die Platzhalter", () => {
    const holes = (s) => (s.match(/\{\w+\}/g) ?? []).sort();
    for (const [de, en] of Object.entries(EN)) expect(holes(en), de).toEqual(holes(de));
  });

  it("folgt der Sprache des Browsers", () => {
    expect(tr("Mit Velo laden")).toBe("Mit Velo laden");
    speak("de-AT");
    expect(tr("Mit Velo laden")).toBe("Mit Velo laden");
    speak("fr");
    expect(tr("Mit Velo laden")).toBe("Download with Velo");
    expect(tr("verbunden · {version}", { version: "1.2" })).toBe("connected · 1.2");
    expect(trm("12 Links")).toBe("12 links");
    expect(trm("Netzwerkschnittstelle „Mullvad“ ist nicht verbunden. Downloads sind gesperrt.")).toBe("Network adapter “Mullvad” is not connected. Downloads are blocked.");
  });

  it("hat die Beschreibung in beiden Sprachen", () => {
    const manifest = JSON.parse(read("./manifest.json"));
    expect(manifest.default_locale).toBe("en");
    expect(manifest.description).toBe("__MSG_description__");
    for (const l of ["de", "en"]) {
      const text = JSON.parse(read(`./_locales/${l}/messages.json`)).description.message;
      expect(text.length).toBeGreaterThan(20);
      expect(text.length).toBeLessThanOrEqual(132); // Grenze des Chrome Web Store
    }
  });
});
