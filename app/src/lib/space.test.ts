import { describe, expect, it } from "vitest";
import { fullDrives, parseFolders, recentFolders } from "./space";
import type { Item } from "./types";

const row = (id: number, state: Item["state"], error: string | null) => ({ id, state, error });

describe("fullDrives", () => {
  it("fasst Wartende je Laufwerk zusammen", () => {
    const list = [
      row(1, "queued", "Wartet auf Platz auf C: (es fehlen 12.3 GB)"),
      row(2, "queued", "Wartet auf Platz auf \\\\NAS\\FILME (es fehlen 0.1 GB)"),
      row(3, "queued", "Wartet auf Platz auf C: (es fehlen 40.0 GB)"),
      row(4, "queued", null),
      row(5, "queued", "Keine Verbindung. Velo versucht es von selbst weiter."),
      // Angehalten oder inzwischen gestartet
      row(6, "paused", "Wartet auf Platz auf C: (es fehlen 12.3 GB)"),
      row(7, "running", "Wartet auf Platz auf C: (es fehlen 12.3 GB)"),
    ];
    expect(fullDrives(list)).toEqual([{ drive: "C:", ids: [1, 3] }, { drive: "\\\\NAS\\FILME", ids: [2] }]);
  });
});

describe("zuletzt gewählte Ordner", () => {
  it("der neueste vorn, höchstens fünf, keiner doppelt", () => {
    expect(recentFolders(["D:\\a", "D:\\b"], "d:\\B")).toEqual(["d:\\B", "D:\\a"]);
    expect(recentFolders(["1", "2", "3", "4", "5"], "6")).toEqual(["6", "1", "2", "3", "4"]);
  });
  it("Unlesbares zählt nicht", () => {
    expect(parseFolders('["D:\\\\a", 3, ""]')).toEqual(["D:\\a"]);
    for (const raw of [null, "", "{}", "[", "5"]) expect(parseFolders(raw)).toEqual([]);
  });
});
