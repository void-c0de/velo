import type { Preset } from "../blocks";

export default {
  id: "liquid",
  name: "Liquid Glass",
  text: "Klares Glas, das den Hintergrund bricht",
  order: 10,
  blocks: {
    palette: "liquid", tone: "dark",
    scene: "wallpaper", glass: "liquid",
    layout: "floating", controls: "mac", corners: "pill", density: "normal",
    primary: "glass", button: "glass", tool: "glass", field: "glass", toggle: "glass", popup: "glass",
    row: "glass", bar: "glass", fileicon: "glass", nav: "glass", graph: "area",
    font: "inter", icons: "line",
  },
} satisfies Preset;
