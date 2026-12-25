// Holt Hintergrundbild und Fensterlage von Windows und legt das Bild so auf die Leinwand, wie es der Schreibtisch zeigt.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import type { Backdrop } from "./blocks";
import type { Stage } from "./stage";

export interface Box {
  x: number;
  y: number;
  w: number;
  h: number;
}
type Size = { w: number; h: number };

/** Größer braucht das Bild nicht zu sein, das Glas verwischt es ohnehin */
const MAX_SIDE = 2560;
const MAX_TILES = 4096;

/** Wo das Bild auf dem Bildschirm liegt, in echten Pixeln ab dessen linker oberer Ecke */
export function placement(b: Pick<Backdrop, "fit" | "monitor" | "desktop">, img: Size): Box[] {
  const { monitor: m, desktop: d } = b;
  if (!(img.w > 0 && img.h > 0)) return [];
  const centred = (k: number, area: Box): Box => ({ x: area.x + (area.w - img.w * k) / 2, y: area.y + (area.h - img.h * k) / 2, w: img.w * k, h: img.h * k });
  const own = { x: 0, y: 0, w: m.w, h: m.h };
  switch (b.fit) {
    case "stretch":
      return [own];
    case "center":
      return [centred(1, own)];
    case "fit":
      return [centred(Math.min(m.w / img.w, m.h / img.h), own)];
    case "span":
      return [centred(Math.max(d.w / img.w, d.h / img.h), { x: d.x - m.x, y: d.y - m.y, w: d.w, h: d.h })];
    case "tile": {
      const out: Box[] = [];
      for (let y = 0; y < m.h; y += img.h) for (let x = 0; x < m.w && out.length < MAX_TILES; x += img.w) out.push({ x, y, w: img.w, h: img.h });
      return out;
    }
    default:
      return [centred(Math.max(m.w / img.w, m.h / img.h), own)];
  }
}

/** Lage des Fensters auf seinem Bildschirm in CSS-Pixeln */
export const windowAt = (b: Backdrop, dpr: number) => ({ x: (b.window.x - b.monitor.x) / dpr, y: (b.window.y - b.monitor.y) / dpr, mon: { w: b.monitor.w / dpr, h: b.monitor.h / dpr } });

/** Der Bildschirm als Bild: Farbe, darauf das Hintergrundbild */
async function draw(b: Backdrop, bytes: ArrayBuffer | null): Promise<HTMLCanvasElement> {
  const k = Math.min(1, MAX_SIDE / Math.max(b.monitor.w, b.monitor.h));
  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(b.monitor.w * k));
  canvas.height = Math.max(1, Math.round(b.monitor.h * k));
  const c = canvas.getContext("2d")!;
  c.fillStyle = b.color;
  c.fillRect(0, 0, canvas.width, canvas.height);
  if (bytes) {
    const image = await createImageBitmap(new Blob([bytes])).catch(() => null);
    if (image) {
      c.imageSmoothingQuality = "high";
      c.scale(k, k);
      for (const p of placement(b, { w: image.width, h: image.height })) c.drawImage(image, p.x, p.y, p.w, p.h);
      image.close();
    }
  }
  return canvas;
}

type Target = Pick<Stage, "x" | "y" | "mon" | "touch" | "wallpaper">;

/** Hält Bild und Lage aktuell, bis die Rückgabe aufgerufen wird. Ohne Antwort bleibt die Leinwand, wie sie ist. */
export function follow(stage: Target, dpr: () => number, paint = draw): () => void {
  let done = false;
  let shown = "";
  let off: (() => void) | undefined;

  const take = async (b: Backdrop | null) => {
    if (done || !b) return;
    Object.assign(stage, windowAt(b, dpr()));
    stage.touch();
    const key = JSON.stringify([b.image, b.fit, b.color, b.monitor, b.fit === "span" && b.desktop]);
    if (key === shown) return;
    shown = key;
    const bytes = b.image === null ? null : await invoke<ArrayBuffer>("backdrop_image", { image: b.image }).catch(() => null);
    const canvas = await paint(b, bytes);
    // Inzwischen gilt ein anderes Bild oder die Leinwand ist weg
    if (!done && key === shown) stage.wallpaper(canvas, windowAt(b, dpr()).mon);
  };

  void (async () => {
    try {
      off = await listen<Backdrop>("velo://backdrop", (e) => void take(e.payload));
      if (done) return off();
      await take(await invoke<Backdrop | null>("backdrop"));
    } catch {
      // Kein Windows oder kein Bild: der Grundton der Leinwand reicht
    }
  })();

  return () => {
    done = true;
    off?.();
  };
}
