import type { Preset } from "../blocks";

export default {
  id: "ink",
  name: "Tinte",
  text: "Tiefes Schwarz mit einem Schlag Zinnober",
  order: 70,
  blocks: {
    palette: "ink", tone: "dark",
    scene: "plain", glass: "solid",
    layout: "classic", controls: "windows", corners: "round", density: "airy",
    primary: "flat", button: "flat", tool: "flat", field: "flat", toggle: "flat", popup: "flat",
    row: "flat", bar: "flat", fileicon: "flat", nav: "flat", graph: "bars",
    font: "inter", icons: "bold",
  },
} satisfies Preset;
