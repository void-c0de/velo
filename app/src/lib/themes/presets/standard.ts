import type { Preset } from "../blocks";

export default {
  id: "standard",
  name: "Velo",
  text: "Der gewohnte Look mit Fensterglas von Windows",
  order: 0,
  blocks: {
    palette: "velo", tone: "dark",
    scene: "window", glass: "none",
    layout: "classic", controls: "windows", corners: "round", density: "normal",
    primary: "velo", button: "velo", tool: "velo", field: "velo", toggle: "velo", popup: "velo",
    row: "velo", bar: "velo", fileicon: "velo", nav: "velo", graph: "area",
    font: "system", icons: "line",
  },
} satisfies Preset;
