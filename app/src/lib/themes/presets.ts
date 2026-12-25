// Sammelt alle Presets ein. Ein neues Theme ist eine neue Datei in presets/, mehr nicht.

import type { Preset } from "./blocks";

const files = import.meta.glob<Preset>("./presets/*.ts", { eager: true, import: "default" });

export const PRESETS: readonly Preset[] = Object.values(files).sort((a, b) => a.order - b.order);
