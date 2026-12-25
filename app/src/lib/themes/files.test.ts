// Der Aufbau der Dateien: Wer einen Wert in blocks.ts einträgt, muss auch eine Datei dazu anlegen.
import { describe, expect, it } from "vitest";
import appHtml from "../../app.html?raw";
import { EN } from "../en";
import { BLOCKS, GROUPS, type Block } from "./blocks";
import { contrast, over, parseHex } from "./color";
import { PRESETS } from "./presets";

const raw = import.meta.glob<string>("./css/**/*.css", { query: "?raw", import: "default", eager: true });
const files = new Map(Object.entries(raw).map(([path, css]) => [path.replace("./css/", "").replace(".css", ""), css.replace(/\/\*[\s\S]*?\*\//g, "")]));

/** Bausteine mit eigenen Regeln und der Wert, der das Aussehen aus den Komponenten lässt */
const STYLED: Partial<Record<Block, string>> = { glass: "none", layout: "classic", controls: "windows", corners: "round", density: "normal", font: "system", icons: "line" };
const PARTS = ["primary", "button", "tool", "field", "toggle", "popup", "row", "bar", "fileicon", "nav"] as const;

describe("Dateien der Bausteine", () => {
  it("gibt es zu jedem Wert, außer zu dem, der nichts ändert", () => {
    const want = [...BLOCKS.palette.map((v) => `palette/${v}`), "scene/plain"];
    for (const [block, plain] of [...Object.entries(STYLED), ...PARTS.map((p) => [p, "velo"])]) want.push(...BLOCKS[block as Block].filter((v) => v !== plain).map((v) => `${block}/${v}`));
    expect([...files.keys()].toSorted()).toEqual(want.toSorted());
  });

  it("gelten nur für ihren eigenen Wert", () => {
    for (const [name, css] of files) {
      const [block, value] = name.split("/");
      expect(css, name).toContain(`[data-${block}="${value}"]`);
      for (const [, b, v] of css.matchAll(new RegExp(`\\[data-(${block})="(\\w+)"\\]`, "g"))) expect(`${b}/${v}`, name).toBe(name);
    }
  });

  it("lassen sich verschachteln: eine Probe mitten in einem anderen Theme bleibt davon frei", () => {
    for (const [name, css] of files) {
      const [block, value] = name.split("/");
      if (!(PARTS as readonly string[]).includes(block)) continue;
      expect(css, name).toContain(`@scope ([data-${block}="${value}"]) to (:scope [data-${block}])`);
      expect(css.trimStart(), name).toMatch(/^@layer parts \{/);
    }
  });

  it("der Teile kennen keine festen Farben, nur die der Palette", () => {
    const NAMED = /(?<![\w-])(white|black|red|green|blue|yellow|orange|gray|grey|silver|purple|pink|cyan)(?![\w-])/;
    for (const [name, css] of files) {
      if (!(PARTS as readonly string[]).includes(name.split("/")[0])) continue;
      expect(css.match(/#[0-9a-f]{3,8}\b|\b(?:rgba?|hsla?|oklch|oklab|lab|lch|hwb)\([^)]*\)/i)?.[0], name).toBeUndefined();
      expect(css.match(NAMED)?.[0], name).toBeUndefined();
      expect(css, `${name}: Ecken gehören dem Baustein corners`).not.toMatch(/border-radius/);
      expect(css, name).not.toMatch(/backdrop-filter/);
    }
  });
});

describe("Paletten", () => {
  /** Variablen je Ton */
  const vars = (name: string) => {
    const css = files.get(`palette/${name}`)!;
    const out: Record<string, Map<string, string>> = {};
    for (const [, tone, body] of css.matchAll(/\[data-palette="\w+"\]\[data-tone="(dark|light)"\]\s*\{([^}]*)\}/g)) out[tone] = new Map([...body.matchAll(/(--[\w-]+):\s*([^;]+);/g)].map((m) => [m[1], m[2].trim()]));
    return out;
  };
  const known = [...vars("velo").dark.keys()].toSorted();

  it("nennen alle dieselben Variablen, in hell und dunkel, und sonst nichts", () => {
    expect(known.length).toBeGreaterThan(30);
    for (const name of BLOCKS.palette) {
      for (const tone of BLOCKS.tone) expect([...(vars(name)[tone]?.keys() ?? [])].toSorted(), `${name} ${tone}`).toEqual(known);
      const rest = files.get(`palette/${name}`)!.replace(/--[\w-]+:\s*[^;]+;/g, "");
      expect(rest.match(/[\w-]+\s*:\s*[^;{}]+;/)?.[0], name).toBeUndefined();
    }
  });

  it("sind auf ihrer Grundfläche und auf Scheiben lesbar", () => {
    for (const name of BLOCKS.palette)
      for (const tone of BLOCKS.tone) {
        const v = vars(name)[tone];
        const c = (k: string) => v.get(k)!;
        for (const ground of ["--base", "--panel"]) {
          expect(parseHex(c(ground)), `${name} ${tone} ${ground}`).not.toBeNull();
          for (const [k, min] of [["--text", 7], ["--text-dim", 4.5], ["--text-faint", 3], ["--accent", 3], ["--ok", 3], ["--warn", 3], ["--bad", 3]] as const)
            expect(contrast(over(c(k), c(ground)), c(ground)), `${name} ${tone} ${k} auf ${ground}`).toBeGreaterThanOrEqual(min);
        }
        for (const k of ["--accent", "--accent-2"]) expect(contrast(c("--on-accent"), c(k)), `${name} ${tone} ${k}`).toBeGreaterThanOrEqual(4.5);
      }
  });
});

describe("Start ohne Aufblitzen", () => {
  it("app.html trägt die Bausteine des gewohnten Looks", () => {
    const html = appHtml.match(/<html[^>]*>/)![0];
    const attrs = Object.fromEntries([...html.matchAll(/data-(\w+)="(\w+)"/g)].map((m) => [m[1], m[2]]));
    expect(attrs).toEqual(PRESETS[0].blocks);
  });
});

it("Texte der Auswahl sind übersetzt", () => {
  for (const text of [...PRESETS.map((p) => p.text), ...GROUPS.map((g) => g.title)]) expect(EN[text], text).toBeTruthy();
});
