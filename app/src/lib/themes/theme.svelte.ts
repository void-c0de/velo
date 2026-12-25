// Das Aussehen: Theme, selbst getauschte Bausteine, Ausprobieren. Setzt je Baustein ein Attribut am
// <html> (data-bar="gloss"), danach richten sich die Dateien in css/ und die Leinwand.

import { invoke } from "@tauri-apps/api/core";
import { flushSync } from "svelte";
import { dl } from "../downloads.svelte";
import { reduced } from "../motion";
import { BLOCKS, type Block, type Blocks, type LookSettings, type Own, type SavedLook, type WindowLook } from "./blocks";
import { accentVars, parseColor, type Rgb } from "./color";
import { compose, isGlass, needsStage, type Look } from "./glass";
import { PRESETS } from "./presets";
import { complete, resolve, windowRadius } from "./resolve";

/** Gemerkt für den nächsten Start: app.html setzt `attrs` und `vars`, bevor irgendetwas gemalt wird */
const MEMO = "velo-look";
const WAIT = 250;

function remembered(): LookSettings | null {
  if (typeof document === "undefined") return null;
  try {
    const { theme, own } = JSON.parse(localStorage.getItem(MEMO) ?? "") as { theme: unknown; own: unknown };
    return typeof theme === "string" && own && typeof own === "object" ? complete({ theme, own: own as Own }) : null;
  } catch {
    return null;
  }
}

class Theme {
  readonly presets = PRESETS;
  #memo = remembered();
  #trial = $state.raw<Own>({});
  #timer: ReturnType<typeof setTimeout> | undefined;
  #told = "";
  /** Kein WebGL auf diesem PC */
  #noStage = $state(false);

  /** Einstellung des Nutzers, vollständig. Vor dem Laden gilt der gemerkte Stand. */
  readonly settings: LookSettings = $derived(dl.settings ? complete(dl.settings.look) : (this.#memo ?? complete(null)));
  readonly #now = $derived(resolve({ theme: this.settings.theme, own: { ...this.settings.own, ...this.#trial } }));
  /** Was gerade gilt, samt Ausprobiertem */
  readonly blocks: Blocks = $derived(this.#now.blocks);
  /** Was das Theme ohne eigene Wahl hätte */
  readonly inherited: Blocks = $derived(this.#now.inherited);
  /** Freie Akzentfarbe, die gerade gilt. null: die der Palette. */
  readonly color: string | null = $derived(this.#now.accent);
  readonly #kept = $derived(resolve(this.settings));
  /** Was gewählt ist, ohne Ausprobiertes */
  readonly settled: Blocks = $derived(this.#kept.blocks);
  /** Was wirklich selbst getauscht ist */
  readonly swapped: string[] = $derived(
    Object.keys(this.settings.own).filter((k) => (k === "accent" ? this.#kept.accent !== null : k in BLOCKS && this.settled[k as Block] === this.settings.own[k])),
  );
  /** Was das Fenster wissen muss */
  readonly window: WindowLook = $derived({
    material: this.blocks.scene === "window" ? (dl.settings?.window_effect ?? "acrylic") : "none",
    radius: windowRadius(this.blocks),
    light: this.blocks.tone === "light",
  });

  /** Im Vollbild rundet Windows nicht. Setzt die Titelleiste. */
  maximized = $state(false);
  /** Antwort von Windows auf `apply_look`: die Rundung, die das Fenster wirklich hat */
  #real = $state.raw<{ key: string; radius: number } | null>(null);
  /** Rundung, nach der sich die Oberfläche richtet */
  readonly radius: number = $derived(this.maximized ? 0 : this.#real?.key === JSON.stringify(this.window) ? this.#real.radius : this.window.radius);

  /** Die Leiste „Aussehen anpassen“ ist offen */
  customizing = $state(false);

  /** Für die Leinwand. null: Es braucht keine. */
  look = $state.raw<Look | null>(null);
  /** Zählt hoch, sobald ein neues Aussehen gilt. Wer Farben oder Maße aus dem CSS liest, hängt sich hier an. */
  rev = $state(0);

  /** Ändert Teile der Einstellung. Gespeichert wird gesammelt, damit ein Farbregler nicht hundertmal schreibt. */
  change(patch: Partial<LookSettings>) {
    this.#trial = {};
    dl.previewSettings({ look: { ...this.settings, ...patch } });
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.flush(), WAIT);
  }

  /** Schreibt eine noch wartende Änderung sofort */
  flush() {
    if (this.#timer === undefined) return;
    clearTimeout(this.#timer);
    this.#timer = undefined;
    void dl.saveSettings({ look: this.settings });
  }

  /** Wechselt das Theme, die eigene Wahl bleibt. Mit `origin` deckt sich das neue von dort aus auf. */
  choose(id: string, origin?: { x: number; y: number }) {
    const change = () => this.change({ theme: id });
    if (!origin || reduced() || typeof document === "undefined" || !document.startViewTransition) return change();
    const shown = document.startViewTransition(() => flushSync(change));
    const far = Math.hypot(Math.max(origin.x, innerWidth - origin.x), Math.max(origin.y, innerHeight - origin.y));
    const at = `at ${origin.x}px ${origin.y}px`;
    shown.ready
      .then(() => document.documentElement.animate({ clipPath: [`circle(0 ${at})`, `circle(${far}px ${at})`] }, { duration: 520, easing: "cubic-bezier(0.22, 1, 0.36, 1)", pseudoElement: "::view-transition-new(root)" }))
      .catch(() => {}); // übersprungen, das Theme gilt trotzdem
    this.#passClicks(shown);
  }

  /** Beim Aufdecken trifft jeder Klick nur das ganze Dokument. Er beendet es deshalb und gilt dem, was darunter liegt. */
  #passClicks(shown: ViewTransition) {
    this.#covered?.abort();
    const stop = (this.#covered = new AbortController());
    const missed = (e: MouseEvent) => {
      if (e.target !== document.documentElement) return;
      e.preventDefault(); // der Fokus bleibt, wo er ist
      shown.skipTransition();
      if (e.type !== "click") return;
      void shown.finished.then(() => {
        const under = document.elementFromPoint(e.clientX, e.clientY);
        if (!(under instanceof HTMLElement || under instanceof SVGElement) || under === document.documentElement) return;
        under.closest<HTMLElement>("button, a, input, select, textarea")?.focus({ preventScroll: true });
        under.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, clientX: e.clientX, clientY: e.clientY }));
      });
    };
    for (const type of ["mousedown", "click"] as const) window.addEventListener(type, missed, { capture: true, signal: stop.signal });
    // Etwas länger: Das Drücken kann noch hineinfallen und das Loslassen nicht mehr
    void shown.finished.then(() => setTimeout(() => stop.abort(), 400));
  }
  #covered: AbortController | undefined;

  /** Tauscht einen Baustein. null: wieder wie im Theme. */
  swap(block: Block, value: string | null) {
    this.#own(block, value);
  }

  /** Freie Akzentfarbe als „#rrggbb“. null: wieder die der Palette. */
  accent(color: string | null) {
    this.#own("accent", color);
  }

  #own(key: string, value: string | null) {
    const own = { ...this.settings.own };
    if (value === null) delete own[key];
    else own[key] = value;
    this.change({ own });
  }

  /** Alles wieder wie im Theme */
  reset() {
    this.change({ own: {} });
  }

  /** Merkt sich die jetzige Mischung. Ein vorhandener Name wird ersetzt. */
  save(name: string) {
    name = name.trim();
    if (!name) return;
    const { theme, own, saved } = this.settings;
    const entry: SavedLook = { name, theme, own: { ...own } };
    const at = saved.findIndex((s) => s.name === name);
    this.change({ saved: at < 0 ? [...saved, entry] : saved.with(at, entry) });
  }

  load(look: SavedLook) {
    this.change({ theme: look.theme, own: { ...look.own } });
  }

  remove(name: string) {
    this.change({ saved: this.settings.saved.filter((s) => s.name !== name) });
  }

  /** Gilt gerade genau dieses eigene Theme? */
  uses(look: SavedLook): boolean {
    const { theme, own } = this.settings;
    const keys = Object.keys(own);
    return look.theme === theme && keys.length === Object.keys(look.own).length && keys.every((k) => own[k] === look.own[k]);
  }

  /** Zeigt einen Wert, ohne ihn zu speichern. null: diesen Baustein wieder zeigen, wie er ist.
   *  Bei „accent“ zeigt ein leerer Text die Farbe der Palette. */
  preview(block: Block | "accent", value: string | null) {
    const { [block]: had, ...rest } = this.#trial;
    if (had === undefined && value === null) return;
    this.#trial = value === null ? rest : { ...rest, [block]: value };
  }

  /** Die Leinwand geht hier nicht: deckende Flächen statt Glas. `false`: neuer Versuch. */
  withoutStage(off = true) {
    this.#noStage = off;
  }

  /** Überträgt alles ans Dokument. Läuft in einem Effekt der Hauptseite. */
  apply() {
    const { blocks, accent } = this.#now;
    const root = document.documentElement;
    for (const [block, value] of Object.entries(blocks)) root.dataset[block] = value;
    const vars: Record<string, string> = { ...(accent && accentVars(accent, blocks.tone)), "--window-radius": `${this.radius}px` };
    for (const name of Array.from(root.style)) if (name.startsWith("--") && !(name in vars)) root.style.removeProperty(name);
    for (const [name, value] of Object.entries(vars)) root.style.setProperty(name, value);

    const wanted = needsStage(blocks);
    if (!wanted) delete root.dataset.stage;
    else root.dataset.stage = this.#noStage ? "off" : isGlass(blocks) ? "glass" : "scene";
    const css = getComputedStyle(root);
    const color = (name: string): Rgb => {
      const c = parseColor(css.getPropertyValue(name));
      return c ? [c[0], c[1], c[2]] : [0.1, 0.1, 0.13];
    };
    const ink = (name: string) => css.getPropertyValue(name).trim() || (blocks.tone === "light" ? "#000000" : "#ffffff");
    this.look = wanted && !this.#noStage ? { ...compose(blocks, { base: color("--base"), panel: color("--panel"), accent: color("--accent"), dim: ink("--text-dim"), faint: ink("--text-faint") }), radius: this.radius } : null;
    this.#remember(blocks, vars);
    this.#tell();
    this.rev = ++this.#count;
  }
  #count = 0;

  #remember(attrs: Blocks, vars: Record<string, string>) {
    if (!dl.settings || Object.keys(this.#trial).length) return;
    const { theme, own } = this.settings;
    try {
      localStorage.setItem(MEMO, JSON.stringify({ theme, own, attrs, vars }));
    } catch {
      // voll oder gesperrt: dann eben mit kurzem Umschalten beim nächsten Start
    }
  }

  /** Material, Ecken und Ton ans Fenster, nur bei Änderungen */
  #tell() {
    const look = this.window;
    const key = JSON.stringify(look);
    if (!dl.settings || key === this.#told) return;
    this.#told = key;
    void Promise.resolve(invoke<number | null>("apply_look", { look }))
      .then((radius) => typeof radius === "number" && (this.#real = { key, radius }))
      .catch(() => {});
  }
}

export const theme = new Theme();
