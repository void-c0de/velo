import { i18n, num, tr } from "./i18n.svelte";
import type { DlState, Kind } from "./types";

const UNITS = ["B", "KB", "MB", "GB", "TB"];

/** 1536 -> "1,5 KB" (binäre Einheiten, Komma je nach Sprache). */
export function bytes(n: number | null | undefined): string {
  if (n == null || !isFinite(n)) return "–";
  let v = Math.max(0, n);
  let i = 0;
  while (v >= 1024 && i < UNITS.length - 1) {
    v /= 1024;
    i++;
  }
  const digits = i === 0 ? 0 : v >= 100 ? 0 : v >= 10 ? 1 : 2;
  return `${num(v, digits)} ${UNITS[i]}`;
}

export function speed(bps: number): string {
  return bps < 1 ? "–" : `${bytes(bps)}/s`;
}

const MB = 1024 * 1024;

/** Freies Tempolimit in MB/s („2,5“) als Bytes/s, 0 = unbegrenzt. null: keine brauchbare Zahl. */
export function parseLimit(text: string): number | null {
  const m = /^(\d{1,6}(?:[.,]\d+)?)(?:\s*MB\/s)?$/i.exec(text.trim());
  if (!m) return null;
  const bps = Math.round(Number(m[1].replace(",", ".")) * MB);
  // Eine Eingabe knapp über 0 soll bremsen, nicht anhalten
  return bps === 0 && !/[1-9]/.test(m[1]) ? 0 : Math.max(1024, bps);
}

/** Eingestelltes Limit für das Eingabefeld, leer ohne Limit */
export const limitText = (bps: number): string =>
  bps ? (bps / MB).toLocaleString(i18n.locale, { maximumFractionDigits: 2, useGrouping: false }) : "";

/** Restzeit: "45 s", "3 min", "1 h 20 min", "2 T 4 h". */
export function eta(remaining: number, bps: number): string {
  if (bps < 1 || remaining <= 0) return "";
  const s = Math.round(remaining / bps);
  if (s < 60) return `${s} s`;
  const m = Math.round(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h} h ${m % 60} min`;
  return tr("{d} T {h} h", { d: Math.floor(h / 24), h: h % 24 });
}

export function percent(done: number, total: number | null): number {
  if (!total) return 0;
  return Math.min(100, (done / total) * 100);
}

const KINDS: Record<Exclude<Kind, "other">, string[]> = {
  video: ["mp4", "mkv", "webm", "avi", "mov", "wmv", "flv", "m4v", "ts", "m2ts", "mpg", "mpeg"],
  audio: ["mp3", "flac", "wav", "aac", "m4a", "ogg", "opus", "wma", "alac"],
  archive: ["zip", "rar", "7z", "tar", "gz", "bz2", "xz", "zst", "iso", "img", "cab"],
  program: ["exe", "msi", "msix", "appx", "dmg", "pkg", "deb", "rpm", "apk", "appimage", "bat", "cmd"],
  document: ["pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx", "odt", "txt", "rtf", "epub", "csv", "md"],
  image: ["jpg", "jpeg", "png", "gif", "webp", "avif", "bmp", "tif", "tiff", "svg", "heic", "psd", "raw"],
};

/** Dateityp aus der Endung; erkennt auch "film.part3.rar" und "a.tar.gz". */
export function kindOf(filename: string): Kind {
  const m = filename.toLowerCase().match(/\.([a-z0-9]{1,9})$/);
  if (!m) return "other";
  const ext = m[1];
  for (const [k, list] of Object.entries(KINDS)) {
    if (list.includes(ext)) return k as Kind;
  }
  if (/^[r-tz]\d{2}$/.test(ext) || /^\d{3}$/.test(ext)) return "archive"; // .r01, .z01, .001
  return "other";
}

export const KIND_LABEL: Record<Kind, string> = {
  video: "Videos",
  audio: "Musik",
  archive: "Archive",
  program: "Programme",
  document: "Dokumente",
  image: "Bilder",
  other: "Sonstiges",
};

export const STATE_LABEL: Record<DlState, string> = {
  running: "Lädt",
  queued: "Wartet",
  paused: "Pausiert",
  done: "Fertig",
  failed: "Fehler",
};

/** Alle http(s)-, ftp- und magnet-Links aus beliebigem Text (Grundversion; P3 erweitert das). */
export function extractUrls(text: string): string[] {
  const re = /\b(?:https?|ftp):\/\/[^\s<>"'`]+|\bmagnet:\?[^\s<>"'`]+/gi;
  const found = text.match(re) ?? [];
  const cleaned = found.map((u) => u.replace(/[),.;:!?\]}>]+$/, ""));
  return [...new Set(cleaned)];
}
