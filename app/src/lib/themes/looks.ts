// Was der Glas-Zeichner je Theme wissen muss. Farben und Formen der Bedienelemente stehen in themes.css.

export type ThemeId = "standard" | "liquid" | "plasma" | "aurora" | "aero" | "prisma" | "rain";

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
  scene: "wall" | "aurora" | "prisma" | "rain";
  /** Eckenradius des Fensters */
  radius: number;
  light: boolean;
  window: Glass;
  /** Bis zu drei Glassorten für Scheiben */
  kinds: Glass[];
  /** Elemente, die als Scheibe gezeichnet werden. Radius kommt aus dem CSS. */
  panes: [selector: string, kind: number][];
}

const TOOLS = [".add", ".search", ".meter", "main > header > .icon-btn", ".limit > .icon-btn"];

const liquidDark: Look = {
  scene: "wall",
  radius: 26,
  light: false,
  window: { blur: 1.9, sat: 1.45, bevel: 30, bend: 54, fringe: 0.08, rim: 0.32, tint: [0.075, 0.08, 0.11, 0.66], depth: 0.12 },
  kinds: [
    { blur: 1.15, sat: 1.6, bevel: 24, bend: 58, fringe: 0.16, rim: 0.42, tint: [0.1, 0.105, 0.14, 0.58], shadow: 0.85, depth: 0.16 },
    { blur: 0.9, sat: 1.6, bevel: 15, bend: 34, fringe: 0.18, rim: 0.58, tint: [0.17, 0.175, 0.22, 0.46], shadow: 0.45, depth: 0.14 },
  ],
  panes: [["nav", 1], ["aside:not(.hidden)", 1], ...TOOLS.map((s): [string, number] => [s, 2])],
};

export const LOOKS: Record<Exclude<ThemeId, "standard">, Look> & { "liquid-light": Look } = {
  liquid: liquidDark,
  "liquid-light": {
    ...liquidDark,
    light: true,
    window: { ...liquidDark.window, sat: 1.15, rim: 0.5, tint: [0.955, 0.965, 0.99, 0.76], depth: 0.06 },
    kinds: [
      { ...liquidDark.kinds[0], sat: 1.25, rim: 0.5, tint: [1, 1, 1, 0.62], shadow: 0.4, depth: 0.07 },
      { ...liquidDark.kinds[1], sat: 1.25, rim: 0.7, tint: [1, 1, 1, 0.7], shadow: 0.32, depth: 0.06 },
    ],
  },
  plasma: {
    scene: "wall",
    radius: 11,
    light: false,
    window: { blur: 1.55, sat: 1.35, bevel: 10, bend: 12, rim: 0.34, tint: [0.115, 0.13, 0.148, 0.66] },
    kinds: [
      { blur: 1.7, sat: 1.2, bevel: 8, bend: 0, rim: 0.0, tint: [0.055, 0.064, 0.075, 0.72] },
      { blur: 1.4, sat: 1.3, bevel: 6, bend: 5, rim: 0.2, tint: [0.16, 0.18, 0.205, 0.7], shadow: 0.2 },
    ],
    panes: [[".list", 1]],
  },
  aurora: {
    scene: "aurora",
    radius: 18,
    light: false,
    window: { blur: 0, sat: 1.05, bevel: 14, bend: 8, rim: 0.36, tint: [0, 0, 0, 0] },
    kinds: [
      { blur: 0.95, sat: 1.4, bevel: 20, bend: 46, fringe: 0.12, rim: 0.42, tint: [0.015, 0.04, 0.07, 0.5], shadow: 0.6, depth: 0.16 },
      { blur: 0.7, sat: 1.4, bevel: 13, bend: 28, fringe: 0.14, rim: 0.5, tint: [0.03, 0.06, 0.095, 0.44], shadow: 0.35 },
    ],
    panes: [["nav", 1], [".list", 1], ["aside:not(.hidden)", 1], ...TOOLS.map((s): [string, number] => [s, 2])],
  },
  aero: {
    scene: "wall",
    radius: 9,
    light: true,
    window: { blur: 1.18, sat: 1.35, bevel: 9, bend: 14, rim: 0.85, tint: [0.62, 0.8, 0.95, 0.26], gloss: 0.62, glossHeight: 62, depth: 0.2 },
    kinds: [{ blur: 2, sat: 1, bevel: 3, bend: 0, rim: 0.0, tint: [0.985, 0.992, 1, 0.93], shadow: 0.35 }],
    panes: [[".content", 1]],
  },
  prisma: {
    scene: "prisma",
    radius: 16,
    light: false,
    window: { blur: 0, sat: 1.05, bevel: 14, bend: 14, rim: 0.7, tint: [0, 0, 0, 0], hue: 0.85 },
    kinds: [
      { blur: 1.05, sat: 1.2, bevel: 22, bend: 60, fringe: 0.1, rim: 0.62, tint: [0.02, 0.021, 0.03, 0.38], shadow: 0.9, hue: 0.8, depth: 0.12 },
      { blur: 0.8, sat: 1.2, bevel: 13, bend: 34, fringe: 0.12, rim: 0.7, tint: [0.04, 0.041, 0.054, 0.42], shadow: 0.5, hue: 0.8 },
    ],
    panes: [["nav", 1], [".list", 1], ["aside:not(.hidden)", 1], ...TOOLS.map((s): [string, number] => [s, 2])],
  },
  rain: {
    scene: "rain",
    radius: 14,
    light: false,
    window: { blur: 0, sat: 1.12, bevel: 12, bend: 8, rim: 0.32, tint: [0.01, 0.02, 0.04, 0.06] },
    kinds: [
      { blur: 0.34, sat: 1.2, bevel: 16, bend: 26, fringe: 0.08, rim: 0.36, tint: [0.03, 0.042, 0.066, 0.56], shadow: 0.7, depth: 0.12 },
      { blur: 0.5, sat: 1.25, bevel: 12, bend: 20, fringe: 0.08, rim: 0.44, tint: [0.05, 0.066, 0.095, 0.5], shadow: 0.4 },
    ],
    panes: [["nav", 1], [".list", 1], ["aside:not(.hidden)", 1], ...TOOLS.map((s): [string, number] => [s, 2])],
  },
};
