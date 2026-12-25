// Maße, die auch das Skript kennen muss. Die Höhe der Zeile selbst steht in css/density/.

import type { Blocks } from "./blocks";

/** Abstand von Zeile zu Zeile in der Liste: Höhe der Zeile + 4 px */
export const ROW_STEP: Record<Blocks["density"], number> = { compact: 56, normal: 72, airy: 84 };
