// Downloads, die auf freien Platz warten, zusammengefasst nach Laufwerk.

import type { Item } from "./types";

/** Meldung des Kerns, siehe `Error::Space` */
const WAITING = /^Wartet auf Platz auf (.+) \(es fehlen [\d.]+ GB\)$/;

export interface FullDrive {
  drive: string;
  ids: number[];
}

export function fullDrives(items: Pick<Item, "id" | "state" | "error">[]): FullDrive[] {
  const found = new Map<string, number[]>();
  for (const it of items) {
    const drive = it.state === "queued" && it.error ? WAITING.exec(it.error)?.[1] : undefined;
    if (drive) found.set(drive, [...(found.get(drive) ?? []), it.id]);
  }
  return [...found].map(([drive, ids]) => ({ drive, ids }));
}

const MAX_FOLDERS = 5;

/** Zuletzt gewählte Ordner, der neueste vorn */
export function recentFolders(old: string[], dir: string): string[] {
  return [dir, ...old.filter((d) => d.toLowerCase() !== dir.toLowerCase())].slice(0, MAX_FOLDERS);
}

export function parseFolders(raw: string | null): string[] {
  try {
    const list: unknown = JSON.parse(raw ?? "");
    if (Array.isArray(list)) return list.filter((d): d is string => typeof d === "string" && !!d).slice(0, MAX_FOLDERS);
  } catch {
    // unlesbar: keine
  }
  return [];
}

const KEY = "velo.folders";

export function storedFolders(): string[] {
  try {
    return parseFolders(localStorage.getItem(KEY));
  } catch {
    return [];
  }
}

export function rememberFolder(dir: string): string[] {
  const list = recentFolders(storedFolders(), dir);
  try {
    localStorage.setItem(KEY, JSON.stringify(list));
  } catch {
    // Gilt dann nur bis zum Beenden
  }
  return list;
}
