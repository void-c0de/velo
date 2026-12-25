// Macht aus der Einstellung die fertigen Bausteine: das Theme und darüber, was selbst getauscht ist.

import { BLOCKS, DEFAULT_LOOK, type Block, type Blocks, type LookSettings, type Own } from "./blocks";
import { PRESETS } from "./presets";

export interface Resolved {
  /** Kennung des Themes, das wirklich gilt */
  theme: string;
  blocks: Blocks;
  /** Was das Theme ohne eigene Wahl hätte */
  inherited: Blocks;
  /** Freie Farbe als „#rrggbb“ */
  accent: string | null;
}

/** Eigener Wert. Nur echte Einträge zählen, nichts Geerbtes. */
const entry = (own: Own, key: string): unknown => (Object.hasOwn(own, key) ? own[key] : undefined);

/** Unbekanntes Theme: der gewohnte Look. Unbekannter Wert: der des Themes. */
export function resolve(look: { theme: string; own: Own }): Resolved {
  const preset = PRESETS.find((p) => p.id === look.theme) ?? PRESETS.find((p) => p.id === DEFAULT_LOOK.theme) ?? PRESETS[0];
  const inherited = { ...preset.blocks };
  const blocks: Record<string, string> = { ...inherited };
  for (const block of Object.keys(BLOCKS) as Block[]) {
    const value = entry(look.own, block);
    if ((BLOCKS[block] as readonly unknown[]).includes(value)) blocks[block] = value as string;
  }
  const accent = entry(look.own, "accent");
  return {
    theme: preset.id,
    blocks: blocks as Blocks,
    inherited,
    accent: typeof accent === "string" && /^#[0-9a-f]{6}$/i.test(accent) ? accent.toLowerCase() : null,
  };
}

/** Ergänzt, was in einer älteren oder beschädigten Einstellung fehlt */
export function complete(look: Partial<LookSettings> | null | undefined): LookSettings {
  return { ...DEFAULT_LOOK, ...look, own: { ...look?.own }, saved: [...(look?.saved ?? [])] };
}

/** Eckenradius in CSS-Pixeln, je Aufbau von eckig bis ganz rund. 8 ist der von Windows. */
const RADIUS: Record<Blocks["layout"], Record<Blocks["corners"], number>> = {
  classic: { square: 0, small: 4, round: 8, pill: 12 },
  framed: { square: 0, small: 9, round: 12, pill: 16 },
  floating: { square: 0, small: 9, round: 17, pill: 26 },
};
export const windowRadius = (b: Pick<Blocks, "layout" | "corners">): number => RADIUS[b.layout][b.corners];
