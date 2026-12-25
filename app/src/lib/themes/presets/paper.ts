import type { Preset } from "../blocks";

export default {
  id: "paper",
  name: "Papier",
  text: "Weißes Blatt mit feinen Konturen in Tintenblau",
  order: 80,
  blocks: {
    palette: "paper", tone: "light",
    scene: "plain", glass: "solid",
    layout: "floating", controls: "windows", corners: "small", density: "normal",
    primary: "flat", button: "outline", tool: "outline", field: "outline", toggle: "outline", popup: "outline",
    row: "outline", bar: "outline", fileicon: "outline", nav: "flat", graph: "line",
    font: "noto", icons: "duo",
  },
} satisfies Preset;
