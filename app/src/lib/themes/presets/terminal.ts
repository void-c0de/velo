import type { Preset } from "../blocks";

export default {
  id: "terminal",
  name: "Terminal",
  text: "Feste Schrift, harte Kanten und Balken aus Blöcken",
  order: 90,
  blocks: {
    palette: "terminal", tone: "dark",
    scene: "plain", glass: "solid",
    layout: "framed", controls: "windows", corners: "square", density: "compact",
    primary: "outline", button: "outline", tool: "outline", field: "outline", toggle: "outline", popup: "outline",
    row: "outline", bar: "blocks", fileicon: "outline", nav: "outline", graph: "bars",
    font: "mono", icons: "line",
  },
} satisfies Preset;
