import type { Preset } from "../blocks";

export default {
  id: "aurora",
  name: "Polarlicht",
  text: "Nordlicht über einem See, heller bei vollem Tempo",
  order: 30,
  blocks: {
    palette: "aurora", tone: "dark",
    scene: "aurora", glass: "soft",
    layout: "floating", controls: "windows", corners: "round", density: "normal",
    primary: "velo", button: "flat", tool: "glass", field: "glass", toggle: "glass", popup: "glass",
    row: "flat", bar: "velo", fileicon: "velo", nav: "flat", graph: "area",
    font: "system", icons: "line",
  },
} satisfies Preset;
