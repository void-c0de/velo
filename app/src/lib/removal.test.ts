import { describe, expect, it } from "vitest";
import { needsConfirm, reloadText, removalText, startedBytes } from "./removal";
import type { DlState } from "./types";

const GB = 1024 ** 3;
const e = (state: DlState, done = 0, size: number | null = 10 * GB, filename = "film.mkv") => ({ state, done, size, filename });

describe("needsConfirm", () => {
  it("nur Angefangenes braucht eine Rückfrage", () => {
    expect(needsConfirm([e("done", 10 * GB), e("queued"), e("paused"), e("failed")])).toBe(false);
    for (const state of ["running", "queued", "paused", "failed"] as const) {
      expect(needsConfirm([e("done", 10 * GB), e(state, 1)])).toBe(true);
    }
  });
  it("Laufendes zählt immer als angefangen, sein Stand kann veraltet sein", () => {
    expect(needsConfirm([e("running")])).toBe(true);
    expect(removalText([e("running")], false).lines).toEqual(["film.mkv", "Der Download läuft gerade."]);
  });
});

describe("reloadText", () => {
  it("sagt, was verloren geht und was bleibt", () => {
    expect(reloadText([e("paused", 2 * GB)])).toEqual({ title: "Von vorn laden?", lines: ["film.mkv", "Bisher Geladenes (2,00 GB) wird verworfen."] });
    expect(reloadText([e("running")]).lines).toEqual(["film.mkv", "Der Download läuft gerade."]);
    expect(reloadText([e("failed", GB), e("done", 10 * GB)])).toEqual({
      title: "2 Downloads von vorn laden?",
      lines: ["Bisher Geladenes (1,00 GB) wird verworfen.", "Fertige Dateien bleiben, bis die neuen vollständig sind."],
    });
  });
});

describe("startedBytes", () => {
  it("zählt nur die geladenen Daten von Unfertigem", () => {
    expect(startedBytes([e("done", 10 * GB), e("paused", 2 * GB), e("failed", 1 * GB), e("queued")])).toBe(3 * GB);
  });
});

describe("removalText beim Entfernen", () => {
  it("ein Eintrag: Name und was verloren geht", () => {
    expect(removalText([e("paused", 2 * GB)], false)).toEqual({
      title: "Eintrag entfernen?",
      lines: ["film.mkv", "Angefangenes (2,00 GB) wird gelöscht."],
      trashable: false,
    });
  });
  it("mehrere Einträge: Anzahl, und fertige Dateien bleiben", () => {
    expect(removalText([e("paused", 2 * GB), e("queued"), e("done", 10 * GB)], false)).toEqual({
      title: "3 Einträge entfernen?",
      lines: ["Angefangenes (2,00 GB) wird gelöscht.", "Fertige Dateien bleiben auf der Platte."],
      trashable: false,
    });
  });
});

describe("removalText beim Löschen der Datei", () => {
  it("fertige Datei: Name und Größe, Papierkorb möglich", () => {
    expect(removalText([e("done", 0, 3 * GB)], true)).toEqual({ title: "Datei löschen?", lines: ["film.mkv (3,00 GB)"], trashable: true });
    expect(removalText([e("done", 4 * GB, null)], true).lines).toEqual(["film.mkv (4,00 GB)"]);
  });
  it("Angefangenes kommt nie in den Papierkorb", () => {
    expect(removalText([e("paused", 2 * GB)], true)).toEqual({
      title: "Datei löschen?",
      lines: ["film.mkv (2,00 GB)", "Angefangenes wird sofort endgültig gelöscht."],
      trashable: false,
    });
  });
  it("gemischt: zählt nur, was wirklich Daten hat", () => {
    expect(removalText([e("done", 0, 3 * GB), e("paused", 1 * GB), e("queued")], true)).toEqual({
      title: "2 Dateien löschen?",
      lines: [
        "Zusammen 4,00 GB.",
        "Angefangenes wird sofort endgültig gelöscht.",
        "1 Eintrag ohne geladene Daten verschwindet nur aus der Liste.",
      ],
      trashable: true,
    });
  });
  it("ohne geladene Daten gibt es keine Datei", () => {
    expect(removalText([e("queued")], true)).toEqual({
      title: "Eintrag entfernen?",
      lines: ["film.mkv", "Es ist noch nichts geladen."],
      trashable: false,
    });
  });
});
