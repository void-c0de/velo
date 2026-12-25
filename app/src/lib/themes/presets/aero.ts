import type { Preset } from "../blocks";

export default {
  id: "aero",
  name: "Aero",
  text: "Glänzende Knöpfe und grüne Balken wie bei Windows 7",
  order: 40,
  blocks: {
    palette: "aero", tone: "light",
    scene: "wallpaper", glass: "gloss",
    layout: "framed", controls: "aero", corners: "small", density: "normal",
    primary: "gloss", button: "gloss", tool: "gloss", field: "gloss", toggle: "gloss", popup: "gloss",
    row: "gloss", bar: "gloss", fileicon: "gloss", nav: "gloss", graph: "area",
    font: "system", icons: "line",
  },
} satisfies Preset;
