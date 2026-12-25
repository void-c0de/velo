// Fenster ziehen, minimieren und schließen. Velo legt dabei auf Wunsch einen Effekt darüber.
// Fehlt der Befehl oder scheitert er, macht es das Fenster ganz normal selbst.

import { invoke } from "@tauri-apps/api/core";
import { getCurrentWindow } from "@tauri-apps/api/window";

const either = (command: string, plain: () => Promise<void>) => invoke<void>(command).catch(plain);

export const minimizeWindow = () => either("window_minimize", () => getCurrentWindow().minimize());
export const closeWindow = () => either("window_close", () => getCurrentWindow().close());
export const dragWindow = () => either("window_drag", () => getCurrentWindow().startDragging());

/** Freie Fläche unter dem Zeiger: die Titelleiste oder der Platz darunter neben den Feldern */
export type Zone = "titlebar" | "top" | null;

export interface Press {
  button: number;
  /** Der wievielte Klick in Folge */
  detail: number;
  zone: Zone;
}

/**
 * Was ein Druck der Maustaste mit dem Fenster macht. null: nichts, oder Tauri kümmert sich darum
 * (`data-tauri-drag-region`, ohne Wackeln genau wie immer).
 */
export function pressed(p: Press, on: { wobble: boolean; floating: boolean }): "wobble" | "drag" | "maximize" | null {
  if (p.button !== 0 || p.detail > 2 || !p.zone) return null;
  if (p.zone === "titlebar" ? !on.wobble : !on.floating) return null;
  if (p.detail === 2) return "maximize";
  return on.wobble ? "wobble" : "drag";
}

/** Darauf wird geklickt, nicht gezogen */
const BUSY = 'button, a, input, select, textarea, label, .add, .meter, .menu, [role="menu"], [data-pick-ignore]';
/** So weit reicht „oben“ bei schwebenden Karten: Titelleiste und Kopfzeile */
const TOP = 110;

export function zoneOf(target: EventTarget | null, y: number): Zone {
  if (!(target instanceof Element) || target.closest(BUSY)) return null;
  if (target.closest(".titlebar")) return "titlebar";
  return y < TOP && target.matches(".shell, .content, main, main > header, main > header > *") ? "top" : null;
}
