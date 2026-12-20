// Zeilen mit der Maus umordnen: Rechnen ohne Oberfläche.

/** Ab dieser Strecke ist es Ziehen und kein Klick */
export const DRAG_PX = 6;
/** So nah am Rand beginnt die Liste zu rollen */
const EDGE_PX = 56;
/** Schnellstes Rollen in Pixeln pro Sekunde */
const MAX_SPEED = 1400;

export const movedEnough = (dx: number, dy: number) => Math.hypot(dx, dy) >= DRAG_PX;

/**
 * Lücke, in die der Zeiger zeigt: 0 steht vor der ersten Zeile. `y` ist der Abstand zum Anfang der
 * ganzen Liste, auch wenn der weggerollt ist. `zone`: erste und letzte erlaubte Lücke.
 */
export function dropIndex(y: number, row: number, zone: [number, number]): number {
  return Math.min(zone[1], Math.max(zone[0], Math.round(y / row)));
}

/** Lücken, zwischen denen verschoben werden kann. Null ohne verschiebbare Zeile. */
export function dropZone(visible: number[], movable: ReadonlySet<number>): [number, number] | null {
  const first = visible.findIndex((id) => movable.has(id));
  return first < 0 ? null : [first, visible.findLastIndex((id) => movable.has(id)) + 1];
}

/** Rollen am Rand in Pixeln pro Sekunde, je näher (oder weiter draußen), desto schneller. */
export function edgeSpeed(y: number, height: number): number {
  const edge = Math.min(EDGE_PX, height / 4);
  const pull = y < edge ? y - edge : y > height - edge ? y - (height - edge) : 0;
  return Math.max(-1, Math.min(1, pull / edge)) * MAX_SPEED;
}
