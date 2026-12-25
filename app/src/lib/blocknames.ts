// Namen der Bausteine und ihrer Werte für die Leiste „Aussehen anpassen“.
// `l` ist ein deutscher Schlüssel für tr(), ein bloßer Text ein Eigenname.

import type { Block, Blocks } from "./themes/blocks";

type Name = string | { l: string };

const STYLES = { velo: "Velo", glass: { l: "Glas" }, breeze: "Breeze", gloss: { l: "Glanz" }, flat: { l: "Flach" }, outline: { l: "Kontur" } } satisfies Record<string, Name>;

export const BLOCK_NAMES: { [B in Block]: { label: string; values: Record<Blocks[B], Name> } } = {
  palette: {
    label: "Farbpalette",
    values: { velo: "Velo", liquid: "Liquid", plasma: "Plasma", aurora: { l: "Polarlicht" }, aero: "Aero", prisma: "Prisma", rain: { l: "Regen" }, ink: { l: "Tinte" }, paper: { l: "Papier" }, terminal: "Terminal" },
  },
  tone: { label: "Hell oder dunkel", values: { dark: { l: "Dunkel" }, light: { l: "Hell" } } },
  scene: {
    label: "Hinter der Oberfläche",
    values: { window: { l: "Fensterglas" }, wallpaper: { l: "Dein Bild" }, aurora: { l: "Polarlicht" }, prisma: "Prisma", rain: { l: "Regen" }, plain: { l: "Ruhige Farbe" } },
  },
  glass: { label: "Flächen", values: { none: { l: "Ohne" }, soft: { l: "Milchglas" }, liquid: { l: "Klares Glas" }, gloss: { l: "Glanzglas" }, solid: { l: "Deckend" } } },
  layout: { label: "Aufbau", values: { classic: { l: "Randlos" }, floating: { l: "Schwebend" }, framed: { l: "Im Rahmen" } } },
  controls: { label: "Fensterknöpfe", values: { windows: "Windows", mac: "macOS", kde: "KDE", aero: "Aero" } },
  corners: { label: "Ecken", values: { square: { l: "Eckig" }, small: { l: "Leicht rund" }, round: { l: "Rund" }, pill: { l: "Ganz rund" } } },
  density: { label: "Abstände", values: { compact: { l: "Eng" }, normal: { l: "Normal" }, airy: { l: "Luftig" } } },
  primary: { label: "Hauptknopf", values: STYLES },
  button: { label: "Knöpfe mit Text", values: STYLES },
  tool: { label: "Knöpfe mit Symbol", values: STYLES },
  field: { label: "Eingabefelder", values: STYLES },
  toggle: { label: "Schalter und Regler", values: STYLES },
  popup: { label: "Menüs und Fenster", values: STYLES },
  row: { label: "Markierte Zeile", values: STYLES },
  bar: { label: "Fortschrittsbalken", values: { ...STYLES, blocks: { l: "Blöcke" } } },
  fileicon: { label: "Dateisymbole", values: STYLES },
  nav: { label: "Auswahl in der Seitenleiste", values: STYLES },
  graph: { label: "Tempo-Kurve", values: { area: { l: "Fläche" }, line: { l: "Linie" }, bars: { l: "Säulen" } } },
  font: { label: "Schrift", values: { system: "Windows", inter: "Inter", noto: "Noto Sans", mono: { l: "Feste Breite" } } },
  icons: { label: "Symbole", values: { line: { l: "Linien" }, thin: { l: "Fein" }, bold: { l: "Kräftig" }, duo: { l: "Zweifarbig" } } },
};
