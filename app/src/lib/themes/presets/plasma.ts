import type { Preset } from "../blocks";

export default {
  id: "plasma",
  name: "Plasma",
  text: "Klare Kanten und blaue Rahmen wie unter KDE",
  order: 20,
  blocks: {
    palette: "plasma", tone: "dark",
    scene: "wallpaper", glass: "soft",
    layout: "framed", controls: "kde", corners: "small", density: "normal",
    primary: "breeze", button: "breeze", tool: "breeze", field: "breeze", toggle: "breeze", popup: "breeze",
    row: "breeze", bar: "breeze", fileicon: "breeze", nav: "breeze", graph: "area",
    font: "noto", icons: "line",
  },
} satisfies Preset;
