import { afterEach, describe, expect, it } from "vitest";
import { CORE_EN } from "./core.en";
import { EN } from "./en";
import { bytes, eta, KIND_LABEL, STATE_LABEL } from "./format";
import { i18n, resolveLang, tr, trm, trn } from "./i18n.svelte";
import { SORTS } from "./listview";
import { describeBatch } from "./notices";
import { GROUPS } from "./themes/blocks";
import { PARTS, SCENE } from "./themes/parts";
import { PRESETS } from "./themes/presets";

const ui = import.meta.glob<string>(["./**/*.svelte", "./*.ts", "../routes/*.svelte", "!./*.test.ts", "!./en.ts", "!./core.en.ts", "!./i18n.svelte.ts"], { query: "?raw", import: "default", eager: true });
const rust = import.meta.glob<string>(["../../src-tauri/src/*.rs", "../../../crates/{bridge,core,effects,engine,hosters,nmhost,store}/src/*.rs"], { query: "?raw", import: "default", eager: true });
const extension = import.meta.glob<string>("../../../extension/core.en.js", { query: "?raw", import: "default", eager: true });
const coreSource = import.meta.glob<string>("./core.en.ts", { query: "?raw", import: "default", eager: true });

/** Alle Texte in `tr(…)` und `trn(…)`, auch in Verzweigungen und Textkonstanten daneben */
function usedKeys(code: string): string[] {
  const keys: string[] = [];
  for (const m of code.matchAll(/\btrn?\(/g)) {
    let depth = 1;
    let i = m.index + m[0].length;
    while (depth > 0 && i < code.length) {
      const c = code[i];
      if (c === '"' || c === "'") {
        const end = new RegExp(`^${c}((?:[^${c}\\\\]|\\\\.)*)${c}`).exec(code.slice(i));
        if (end) {
          const before = code.slice(0, i).trimEnd();
          // Verglichene Werte sind keine Texte: `x === "done"`
          if (!/[=!]==?$/.test(before)) keys.push(c === '"' ? JSON.parse(`"${end[1]}"`) : end[1]);
          i += end[0].length;
          continue;
        }
      }
      if (c === "`") {
        i = code.indexOf("`", i + 1) + 1;
        continue;
      }
      // Platzhalter sind Werte, keine Texte
      if (c === "{" && /,\s*$/.test(code.slice(0, i))) {
        let d = 0;
        do {
          if (code[i] === "{") d++;
          if (code[i] === "}") d--;
          i++;
        } while (d > 0);
        continue;
      }
      if (c === "(") depth++;
      if (c === ")") depth--;
      i++;
    }
  }
  return keys;
}

/** Texte in Konstanten, die erst beim Anzeigen übersetzt werden */
const constants = (code: string) =>
  [...code.matchAll(/\b(?:label|keys|l|one|d):\s*"([^"]+)"/g), ...code.matchAll(/^\s+(?:waiting|open|working|captcha|manual|paused): "([^"]+)"/gm), ...code.matchAll(/, "(\{n\} [^"]+)"\]/g)].map((m) => m[1]);

const holes = (s: string) => (s.match(/\{[^}]*\}/g) ?? []).sort();
const SAME = /^(\d+ MB\/s|Alt\+[↑↓]|Mica( Alt)?|Acrylic|Torrents?|Magnets?|Videos?|Enter|F2|Name|Status|down|link|video|archive|folder|document)$/;

describe("Übersetzung", () => {
  afterEach(() => void (i18n.lang = "de"));

  const all: Record<string, string> = { ...CORE_EN, ...EN };

  it("kennt jeden Text der Oberfläche", () => {
    const used = new Set(Object.values(ui).flatMap((code) => [...usedKeys(code), ...constants(code)]));
    for (const label of [...Object.values(KIND_LABEL), ...Object.values(STATE_LABEL), ...SORTS.map((s) => s.label), ...PRESETS.map((p) => p.text), ...GROUPS.map((g) => g.title), ...[...PARTS, SCENE].map((p) => p.label)]) used.add(label);
    for (const what of ["Starttermin", "Pausentermin"]) for (const end of ["(Ortszeit)", "entfernen", "speichern"]) used.add(`${what} ${end}`);
    expect(used.size).toBeGreaterThan(250);
    expect([...used].filter((k) => !(k in all) && !SAME.test(k) && !/^M\d/.test(k))).toEqual([]);
    // Keine Leichen
    expect(Object.keys(EN).filter((k) => !used.has(k))).toEqual([]);
  });

  it("kennt jede Meldung aus dem Kern", () => {
    const missing: string[] = [];
    for (const [file, code] of Object.entries(rust)) {
      const shipped = code.replaceAll("\r\n", "\n").split(/\n#\[cfg\(test\)\]\s*\n(?:pub )?mod /)[0];
      for (const line of shipped.split("\n")) {
        // Das Protokoll ist für die Fehlersuche und bleibt deutsch
        if (/^\s*(\/\/|assert|eprintln|println)|\blogbook::(?:error|info)\(|^\s*(?:error|info)\("|\.expect\(|local\(|unreachable!|Regex|LazyLock|\(\?i\)/.test(line)) continue;
        for (const [, raw] of line.matchAll(/"((?:[^"\\]|\\.)*)"/g)) {
          const german = /[äöüÄÖÜß„]/.test(raw) || /^[A-ZÄÖÜ{][^"]*[a-zäöüß:}]+ [^"]*(?:[.!?]|[a-zäöüß]{2,}|\}|\))$/.test(raw);
          if (!german || /^(SELECT|UPDATE|INSERT|DELETE|ALTER|Bearer|\{SELECT\}|Software)/.test(raw)) continue;
          const key = raw.replaceAll("\\\\", "\\").replaceAll('\\"', '"');
          if (!(key in CORE_EN) && !IGNORED.has(key)) missing.push(`${file.split("/").slice(-3).join("/")}: ${key}`);
        }
      }
    }
    expect(missing).toEqual([]);
  });

  it("behält alle Platzhalter und enthält kein Deutsch", () => {
    for (const [de, en] of Object.entries(all)) {
      expect(holes(en), de).toEqual(holes(de));
      expect(en.trim(), de).not.toBe("");
      expect(en, de).not.toMatch(/[äöüÄÖÜß„]|\b(und|der|die|das|nicht|wird|ist)\b/);
    }
  });

  it("gibt der Erweiterung dieselben Meldungen mit", () => {
    const body = (s: string) => s.replaceAll("\r\n", "\n").replace(/^\/\/.*\n/gm, "").trim();
    expect(body(Object.values(extension)[0] ?? "")).toBe(body(Object.values(coreSource)[0]));
  });

  it("übersetzt Texte, Mehrzahl und Zahlen", () => {
    expect(tr("Fortsetzen")).toBe("Fortsetzen");
    expect(bytes(1536)).toBe("1,50 KB");
    i18n.lang = "en";
    expect(tr("Fortsetzen")).toBe("Resume");
    expect(trn(1, "{n} Link gefunden", "{n} Links gefunden")).toBe("1 link found");
    expect(trn(3, "{n} Link gefunden", "{n} Links gefunden")).toBe("3 links found");
    expect(bytes(1536)).toBe("1.50 KB");
    expect(eta(187200, 1)).toBe("2 d 4 h");
    expect(describeBatch({ new: 2, resumed: 0, already: 1, browser: 0, errors: [] })?.text).toBe("2 added, 1 already there");
  });

  it("übersetzt Meldungen aus dem Kern, auch verschachtelte", () => {
    const text = "Netzwerkschnittstelle „Mullvad“ ist nicht verbunden. Downloads sind gesperrt.";
    expect(trm(text)).toBe(text);
    i18n.lang = "en";
    expect(trm(text)).toBe("Network adapter “Mullvad” is not connected. Downloads are blocked.");
    expect(trm("Nicht geladen: „a.zip“. Server antwortet mit Status 404")).toBe("Not downloaded: “a.zip”. Server responded with status 404");
    expect(trm("Etwas ganz anderes")).toBe("Etwas ganz anderes");
    // Namen mit Sonderzeichen bleiben, wie sie sind
    expect(trm("Ordner nicht gefunden: D:\\$& {x}")).toBe("Folder not found: D:\\$& {x}");
  });

  it("folgt Windows, solange nichts eingestellt ist", () => {
    expect(resolveLang("auto", "de-AT")).toBe("de");
    expect(resolveLang(undefined, "en-US")).toBe("en");
    expect(resolveLang("auto", "fr-FR")).toBe("en");
    expect(resolveLang("de", "en-US")).toBe("de");
    expect(resolveLang("en", "de-DE")).toBe("en");
  });
});

/** Nie sichtbar für den Nutzer */
const IGNORED = new Set<string>([
  // Vergleichstexte aus 7-Zip und von Webseiten
  "Symbolic Link",
  "Hard Link",
  "Copy Link",
  "Alternate Stream",
  "Volume Index",
  "Cannot open encrypted archive",
  "Cannot open the file as",
  "Wrong password",
  "Wrong password?",
  "Data Error",
  "Headers Error",
  "Unexpected end of data",
  "Unexpected end of archive",
  "Is not archive",
  "Invalid or Deleted File",
  "Quota exceeded",
  // Dateinamen, Anmeldung im Browser, Windows-Anmeldeinformationen
  "{stem} ({i}){ext}",
  "{} {}",
  "{} {} {}",
  "Velo Download-Manager",
  "Archivpasswort {}",
  // Zeilen im Protokoll
  "{at} {text}",
  "{} {mark} [{area}] {text}",
  "{}        … noch {n}-mal",
  "{:04}-{:02}-{:02} {:02}:{:02}:{:02}",
]);
