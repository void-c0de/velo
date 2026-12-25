// Rechnen mit Farben: Kontrast nach WCAG und alles, was an einer frei gewählten Akzentfarbe hängt.

import type { Blocks } from "./blocks";

export type Rgb = [number, number, number];

/** „#rrggbb“ → Anteile von 0 bis 1 */
export function parseHex(color: string): Rgb | null {
  const m = /^#([0-9a-f]{2})([0-9a-f]{2})([0-9a-f]{2})$/i.exec(color.trim());
  return m && [parseInt(m[1], 16) / 255, parseInt(m[2], 16) / 255, parseInt(m[3], 16) / 255];
}

/**
 * Farbe aus dem CSS als Anteile samt Deckkraft. Beim Bauen wird das CSS gekürzt: Aus
 * „rgba(255, 255, 255, 0.5)“ wird „#ffffff80“, aus „#ffffff“ wird „#fff“.
 */
export function parseColor(color: string): [...Rgb, number] | null {
  const text = color.trim();
  let hex = /^#([0-9a-f]{3,4}|[0-9a-f]{6}|[0-9a-f]{8})$/i.exec(text)?.[1];
  if (hex) {
    if (hex.length < 6) hex = hex.replace(/./g, "$&$&");
    const [r, g, b, a = 1] = hex.match(/../g)!.map((v) => parseInt(v, 16) / 255);
    return [r, g, b, a];
  }
  const m = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)(?:\s*[,/]\s*([\d.]+)(%?))?\s*\)$/i.exec(text);
  return m && [+m[1] / 255, +m[2] / 255, +m[3] / 255, m[4] ? +m[4] / (m[5] ? 100 : 1) : 1];
}

const toHex = (c: Rgb): string => "#" + c.map((v) => Math.round(Math.min(1, Math.max(0, v)) * 255).toString(16).padStart(2, "0")).join("");
const mix = (a: Rgb, b: Rgb, t: number): Rgb => [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t];

/** Halbdurchsichtige Farbe auf einem deckenden Grund */
export function over(color: string, ground: string): string {
  const c = parseColor(color);
  if (!c) return color;
  return toHex(mix(parseHex(ground)!, [c[0], c[1], c[2]], c[3]));
}

function luminance(c: Rgb): number {
  const [r, g, b] = c.map((v) => (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4));
  return 0.2126 * r + 0.7152 * g + 0.0722 * b;
}

export function contrast(a: string, b: string): number {
  const [x, y] = [luminance(parseHex(a)!), luminance(parseHex(b)!)];
  return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05);
}

/** Dreht den Farbton um `deg` Grad, Helligkeit und Kraft bleiben ungefähr gleich */
function turn([r, g, b]: Rgb, deg: number): Rgb {
  const c = Math.cos((deg * Math.PI) / 180);
  const s = Math.sin((deg * Math.PI) / 180);
  return [
    (0.213 + c * 0.787 - s * 0.213) * r + (0.715 - c * 0.715 - s * 0.715) * g + (0.072 - c * 0.072 + s * 0.928) * b,
    (0.213 - c * 0.213 + s * 0.143) * r + (0.715 + c * 0.285 + s * 0.14) * g + (0.072 - c * 0.072 - s * 0.283) * b,
    (0.213 - c * 0.213 - s * 0.787) * r + (0.715 - c * 0.715 + s * 0.715) * g + (0.072 + c * 0.928 + s * 0.072) * b,
  ].map((v) => Math.min(1, Math.max(0, v))) as Rgb;
}

/** Alles, was an der Akzentfarbe hängt. Die Schrift darauf hat immer mindestens 4,5:1. */
export function accentVars(accent: string, tone: Blocks["tone"]): Record<string, string> {
  const base = parseHex(accent)!;
  const ink = ["#ffffff", "#0b0d14", "#000000"].find((c) => contrast(c, accent) >= 4.5) ?? "#000000";
  // Zweite Farbe für Verläufe: ein Stück weiter im Farbkreis, soweit die Schrift lesbar bleibt
  const far = turn(base, 28);
  let second = accent;
  for (let t = 1; t > 0; t -= 0.1) {
    const c = toHex(mix(base, far, t));
    if (contrast(ink, c) >= 4.5) {
      second = c;
      break;
    }
  }
  const alpha = (a: number) => `rgba(${base.map((v) => Math.round(v * 255)).join(", ")}, ${a})`;
  return {
    "--accent": accent,
    "--accent-2": second,
    "--accent-soft": alpha(tone === "light" ? 0.15 : 0.18),
    "--accent-glow": alpha(tone === "light" ? 0.22 : 0.32),
    "--knob": alpha(0.45),
    "--on-accent": ink,
    "--flow": "linear-gradient(90deg, var(--accent), var(--accent-2))",
  };
}
