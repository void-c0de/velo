// Baut aus den Bausteinen, was der Glas-Zeichner (stage.ts) wissen muss.

import type { Blocks } from "./blocks";
import { contrast, over, type Rgb } from "./color";
import { windowRadius } from "./resolve";

/** Eigenschaften einer Glassorte */
export interface Glass {
  /** 0 klar, 1 weich, 2 Milchglas */
  blur: number;
  /** Farbkraft des Hintergrunds, 1 = unverändert */
  sat: number;
  /** Breite der gewölbten Kante und Stärke der Brechung in Pixeln */
  bevel: number;
  bend: number;
  tint: [number, number, number, number];
  /** Farbsaum, 0 = keiner */
  fringe?: number;
  /** Helligkeit der Glanzkante */
  rim: number;
  /** Lackglanz oben, `glossHeight` Pixel hoch */
  gloss?: number;
  glossHeight?: number;
  shadow?: number;
  /** Schillern der Kante, 0 bis 1 */
  hue?: number;
  /** Dunkler Saum innen */
  depth?: number;
}

export interface Look {
  /** „wall“: Hintergrundbild, „plain“: ruhiger Verlauf aus der Palette */
  scene: "wall" | "aurora" | "prisma" | "rain" | "plain";
  /** Nur die Scheiben zeichnen, dazwischen bleibt das Fensterglas von Windows sichtbar */
  open: boolean;
  /** Braucht das Hintergrundbild von Windows */
  picture: boolean;
  /** Hellste (dunkler Ton) oder dunkelste (heller Ton) Fläche unter Schrift, als Leuchtdichte nach WCAG */
  limit: number;
  /** Eckenradius des Fensters */
  radius: number;
  light: boolean;
  /** Farben für „plain“ */
  base: Rgb;
  accent: Rgb;
  window: Glass;
  /** Bis zu drei Glassorten für Scheiben */
  kinds: Glass[];
  /** Elemente, die als Scheibe gezeichnet werden, mit der Glassorte ab 1. Radius kommt aus dem CSS. */
  panes: [selector: string, kind: number][];
}

/** Farben aus der Palette, von theme.svelte.ts aus dem CSS gelesen */
export interface Paint {
  base: Rgb;
  panel: Rgb;
  accent: Rgb;
  /** Gedämpfte Schrift, wie sie im CSS steht („#rrggbb“ oder „rgba(…)“) */
  dim: string;
  faint: string;
}

type Sort = Omit<Glass, "tint"> & { a: number };

/** Je Glassorte: Fensterfläche, große Scheiben, kleine Werkzeuge. `a` ist die Deckkraft der Tönung. */
const SORTS: Record<Blocks["glass"], { window: Sort; panel: Sort; tool: Sort }> = {
  none: {
    window: { blur: 1.75, sat: 1.35, bevel: 12, bend: 12, rim: 0.3, a: 0.76 },
    panel: { blur: 1.7, sat: 1.2, bevel: 8, bend: 0, rim: 0, a: 0.8 },
    tool: { blur: 1.4, sat: 1.3, bevel: 6, bend: 5, rim: 0.2, a: 0.7 },
  },
  solid: {
    window: { blur: 1.75, sat: 1.35, bevel: 12, bend: 12, rim: 0.3, a: 0.7 },
    panel: { blur: 1.7, sat: 1.2, bevel: 8, bend: 0, rim: 0, a: 1 },
    tool: { blur: 1.4, sat: 1.3, bevel: 6, bend: 5, rim: 0.2, a: 1 },
  },
  soft: {
    window: { blur: 1.6, sat: 1.35, bevel: 12, bend: 14, rim: 0.34, a: 0.6 },
    panel: { blur: 1.15, sat: 1.35, bevel: 18, bend: 34, fringe: 0.08, rim: 0.36, shadow: 0.55, depth: 0.12, a: 0.56 },
    tool: { blur: 0.8, sat: 1.35, bevel: 12, bend: 24, fringe: 0.1, rim: 0.46, shadow: 0.35, a: 0.5 },
  },
  liquid: {
    window: { blur: 1.9, sat: 1.45, bevel: 30, bend: 54, fringe: 0.08, rim: 0.32, depth: 0.12, a: 0.66 },
    panel: { blur: 1.15, sat: 1.6, bevel: 24, bend: 58, fringe: 0.16, rim: 0.42, shadow: 0.85, depth: 0.16, a: 0.56 },
    tool: { blur: 0.9, sat: 1.6, bevel: 15, bend: 34, fringe: 0.18, rim: 0.58, shadow: 0.45, depth: 0.14, a: 0.46 },
  },
  gloss: {
    window: { blur: 1.18, sat: 1.35, bevel: 9, bend: 14, rim: 0.85, gloss: 0.62, glossHeight: 62, depth: 0.2, a: 0.26 },
    panel: { blur: 2, sat: 1, bevel: 3, bend: 0, rim: 0, shadow: 0.35, a: 0.93 },
    tool: { blur: 1.2, sat: 1.2, bevel: 8, bend: 10, rim: 0.6, gloss: 0.4, glossHeight: 18, shadow: 0.2, a: 0.6 },
  },
};

const TOOLS = { field: [".add", ".search", ".meter"].map((s) => `main > header > ${s}`), tool: ["main > header > .icon-btn", ".limit > .icon-btn"] };

/** Echtes Glas, das den Hintergrund bricht */
export const isGlass = (b: Pick<Blocks, "glass">): boolean => b.glass !== "none" && b.glass !== "solid";
const moves = (scene: Blocks["scene"]) => scene === "aurora" || scene === "prisma" || scene === "rain";

/** Ohne bewegten Hintergrund und ohne Glas braucht es keine Leinwand. */
export const needsStage = (b: Pick<Blocks, "scene" | "glass">): boolean => isGlass(b) || moves(b.scene) || b.scene === "wallpaper";

function panes(b: Blocks): Look["panes"] {
  if (!isGlass(b)) return [];
  const out: Look["panes"] = [];
  const add = (list: string[], kind: number) => list.forEach((s) => out.push([s, kind]));
  if (b.layout === "framed") add([".content"], 1);
  else add(["aside:not(.hidden)"], 1);
  if (b.layout === "floating") {
    add(["nav"], 1);
    // Bei Liquid Glass liegt die Liste direkt auf dem Fenster, außer der Hintergrund ist bewegt
    if (b.glass !== "liquid" || moves(b.scene)) add([".list"], 1);
  }
  if (b.field === "glass") add(TOOLS.field, 2);
  if (b.tool === "glass") add(TOOLS.tool, 2);
  return out;
}

const gray = (v: number) => "#" + Math.round(v * 255).toString(16).padStart(2, "0").repeat(3);

/**
 * Wie hell der Grund werden darf, damit gedämpfte Schrift lesbar bleibt. Etwas strenger als 4,5 und 3,
 * weil bunte Flächen gleicher Leuchtdichte schlechter tragen als graue.
 */
function limitFor(paint: Paint, light: boolean): number {
  const good = (v: number) => contrast(over(paint.dim, gray(v)), gray(v)) >= 5 && contrast(over(paint.faint, gray(v)), gray(v)) >= 3.35;
  // Akzent und Zustandsfarben brauchen auch noch Abstand: nie heller als 0,08, nie dunkler als 0,5
  let v = light ? 0.735 : 0.313;
  while (!good(v) && v > 0.02 && v < 0.98) v += light ? 0.01 : -0.01;
  return v ** 2.2;
}

const lum = (c: number[]) => 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];

/** Dieselbe Rechnung wie `tame` im Shader GLASS: hält den Grund unter Schrift in der Grenze, weich ab dem Knie. */
function tame(c: Rgb, to: Rgb, { limit, light }: Pick<Look, "limit" | "light">): Rgb {
  const a = c.map((v) => v ** 2.2);
  const b = to.map((v) => v ** 2.2);
  const far = (l: number) => (light ? 1 - l : l);
  const d = far(lum(a));
  const max = far(limit);
  const knee = max * 0.55;
  if (d <= knee) return c;
  const want = knee + (max - knee) * (1 - Math.exp(-(d - knee) / (max - knee)));
  const t = Math.min(1, Math.max(0, (want - d) / Math.min(far(lum(b)) - d, -1e-4)));
  return a.map((v, i) => (v + (b[i] - v) * t) ** (1 / 2.2)) as Rgb;
}

/** Farbe einer Glasfläche vor einem einfarbigen Bild, `gloss` 1 = mitten im Lackglanz. Für die Prüfung der Lesbarkeit. */
export function shade(picture: Rgb, g: Glass, look: Pick<Look, "limit" | "light">, gloss: number): Rgb {
  const l = lum(picture);
  const to = g.tint.slice(0, 3) as Rgb;
  const c = picture.map((v, i) => {
    const s = Math.max(0, l + (v - l) * g.sat);
    return Math.min(1, s + (to[i] - s) * g.tint[3] + (g.gloss ?? 0) * 0.46 * gloss);
  }) as Rgb;
  return tame(c, to, look);
}

export function compose(b: Blocks, paint: Paint): Look {
  const light = b.tone === "light";
  const sort = SORTS[b.glass];
  const make = ({ a, ...g }: Sort, [r, g2, bl]: Rgb, alpha = a): Glass => ({
    ...g,
    // Auf hellem Glas wirken Farbkraft und Schatten schnell schmutzig
    sat: light ? 1 + (g.sat - 1) * 0.45 : g.sat,
    shadow: (g.shadow ?? 0) * (light ? 0.55 : 1),
    depth: (g.depth ?? 0) * (light ? 0.45 : 1),
    hue: b.scene === "prisma" ? 0.8 : 0,
    tint: [r, g2, bl, alpha],
  });
  // Helle Schrift verzeiht mehr als dunkle: Heller Ton braucht mehr Tönung
  const more = (a: number) => (light ? Math.min(1, a + (1 - a) * 0.35) : a);
  let ground = make(sort.window, paint.base, b.glass === "gloss" ? sort.window.a : more(sort.window.a));
  if (moves(b.scene)) {
    // Die Szene selbst ist die Schau. Wo Schrift direkt auf ihr liegt, braucht sie Ruhe.
    const calm = b.glass === "none" || b.layout === "classic";
    const gloss = b.glass === "gloss";
    ground = {
      ...make({ ...(gloss ? sort.window : {}), blur: calm ? 1.35 : 0, sat: 1.05, bevel: gloss ? 9 : 14, bend: 10, rim: b.scene === "prisma" ? 0.7 : gloss ? 0.6 : 0.36, a: 0 }, paint.base),
      tint: [...paint.base, calm ? (b.glass === "none" ? 0.5 : 0.34) : light ? 0.12 : 0],
    };
  }
  return {
    scene: b.scene === "wallpaper" || b.scene === "window" ? "wall" : b.scene,
    open: b.scene === "window",
    picture: b.scene === "wallpaper" || b.scene === "rain",
    limit: limitFor(paint, light),
    radius: windowRadius(b),
    light,
    base: paint.base,
    accent: paint.accent,
    window: ground,
    kinds: [make(sort.panel, paint.panel, more(sort.panel.a)), make(sort.tool, paint.panel, more(sort.tool.a))],
    panes: panes(b),
  };
}
