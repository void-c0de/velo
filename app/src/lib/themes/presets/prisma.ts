import type { Preset } from "../blocks";

export default {
  id: "prisma",
  name: "Prisma",
  text: "Schwarze Seide mit schillernden Kanten",
  order: 50,
  blocks: {
    palette: "prisma", tone: "dark",
    scene: "prisma", glass: "liquid",
    layout: "floating", controls: "windows", corners: "round", density: "normal",
    primary: "flat", button: "outline", tool: "glass", field: "glass", toggle: "outline", popup: "glass",
    row: "glass", bar: "velo", fileicon: "outline", nav: "outline", graph: "line",
    font: "system", icons: "thin",
  },
} satisfies Preset;
