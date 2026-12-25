import type { Preset } from "../blocks";

export default {
  id: "rain",
  name: "Regen",
  text: "Tropfen auf der Scheibe, dahinter die Stadt",
  order: 60,
  blocks: {
    palette: "rain", tone: "dark",
    scene: "rain", glass: "soft",
    layout: "floating", controls: "windows", corners: "round", density: "normal",
    primary: "flat", button: "flat", tool: "glass", field: "glass", toggle: "flat", popup: "flat",
    row: "flat", bar: "velo", fileicon: "velo", nav: "flat", graph: "area",
    font: "system", icons: "line",
  },
} satisfies Preset;
