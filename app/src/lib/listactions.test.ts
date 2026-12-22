import { CORE_EN } from "./core.en";
import { describe, expect, it } from "vitest";
import { archiveKey, archiveParts, archivePick, archiveToOffer, canStartNow, clearText, neighbor, survivor, tally } from "./listactions";
import type { DlState } from "./types";

const it_ = (id: number, state: DlState, filename = `${id}.zip`) => ({ id, state, filename });

describe("tally", () => {
  it("zählt, worauf jeder Knopf der Aktionsleiste wirkt", () => {
    const list = [it_(1, "running"), it_(2, "queued"), it_(3, "paused"), it_(4, "failed"), it_(5, "done"), it_(6, "done")];
    expect(tally(list)).toEqual({ total: 6, pausable: 2, resumable: 2, done: 2, unfinished: 4 });
  });
  it("leere Liste", () => {
    // Wartet auf einen frischen Link: anhalten geht, und fortsetzen auch
    const waits = "Der Link ist abgelaufen. Velo wartet auf einen frischen aus dem Browser.";
    expect(Object.keys(CORE_EN)).toContain(waits);
    expect(tally([{ state: "paused", error: waits }])).toEqual({ total: 1, pausable: 1, resumable: 1, done: 0, unfinished: 1 });
    expect(tally([{ state: "paused", error: "Etwas anderes" }]).pausable).toBe(0);
    expect(tally([])).toEqual({ total: 0, pausable: 0, resumable: 0, done: 0, unfinished: 0 });
  });
});

describe("clearText", () => {
  it("nennt alle betroffenen und die unfertigen Einträge", () => {
    expect(clearText({ total: 12, unfinished: 3 })).toBe("12 Einträge werden entfernt, davon 3 noch nicht fertig.");
    expect(clearText({ total: 1, unfinished: 1 })).toBe("1 Eintrag wird entfernt, er ist noch nicht fertig.");
    expect(clearText({ total: 2, unfinished: 2 })).toBe("2 Einträge werden entfernt, alle noch nicht fertig.");
  });
});

describe("canStartNow", () => {
  it("wartende ja, solange keine Wartezeit des Hosters läuft", () => {
    expect(canStartNow({ state: "queued" }, 100)).toBe(true);
    expect(canStartNow({ state: "queued", retry_at: 90 }, 100)).toBe(true);
    expect(canStartNow({ state: "queued", retry_at: 200 }, 100)).toBe(false);
    expect(canStartNow({ state: "queued", scheduled_at: 200 }, 100)).toBe(true);
    expect(canStartNow({ state: "running" }, 100)).toBe(false);
  });
  it("ist nur der Server ausgelastet, geht es von Hand sofort", () => {
    expect(canStartNow({ state: "queued", retry_at: 200, error: "Der Server ist gerade ausgelastet. Velo versucht es von selbst weiter." }, 100)).toBe(true);
  });
});

describe("neighbor", () => {
  it("wandert durch die Liste und bleibt an den Enden stehen", () => {
    expect(neighbor([1, 2, 3], 2, 1)).toBe(3);
    expect(neighbor([1, 2, 3], 2, -1)).toBe(1);
    expect(neighbor([1, 2, 3], 3, 1)).toBe(3);
    expect(neighbor([1, 2, 3], 1, -1)).toBe(1);
  });
  it("ohne Auswahl beginnt es am Anfang oder Ende", () => {
    expect(neighbor([1, 2, 3], null, 1)).toBe(1);
    expect(neighbor([1, 2, 3], 99, -1)).toBe(3);
    expect(neighbor([], null, 1)).toBeNull();
  });
});

describe("survivor", () => {
  const gone = (...ids: number[]) => new Set(ids);
  it("der nächste übrige Eintrag, am Ende der davor", () => {
    expect(survivor([1, 2, 3, 4], 2, gone(2))).toBe(3);
    expect(survivor([1, 2, 3, 4], 2, gone(2, 3))).toBe(4);
    expect(survivor([1, 2, 3, 4], 4, gone(3, 4))).toBe(2);
    expect(survivor([1, 2], 1, gone(1, 2))).toBeNull();
    expect(survivor([1, 2], null, gone(1))).toBeNull();
  });
});

describe("archiveToOffer", () => {
  it("einzelnes Archiv sofort, andere Dateien nie", () => {
    const zip = it_(1, "done", "a.zip");
    expect(archiveToOffer(zip, [zip])).toBe(zip);
    const pdf = it_(2, "done", "a.pdf");
    expect(archiveToOffer(pdf, [pdf])).toBeNull();
  });
  it("mehrteiliges Archiv erst, wenn alle Teile da sind, und dann einmal mit Teil 1", () => {
    const p1 = it_(1, "done", "Film.part1.rar");
    const p2 = it_(2, "done", "film.part2.rar");
    const p3 = it_(3, "running", "Film.part3.rar");
    const other = it_(4, "running", "Serie.part1.rar");
    expect(archiveToOffer(p2, [p1, p2, p3, other])).toBeNull();
    const done3 = it_(3, "done", "Film.part3.rar");
    expect(archiveToOffer(done3, [p1, p2, done3, other])).toBe(p1);
  });
  it("fehlt Teil 1, wird nichts angeboten", () => {
    const p2 = it_(2, "done", "Film.part2.rar");
    expect(archiveToOffer(p2, [p2])).toBeNull();
  });
});

describe("archiveParts", () => {
  const at = (id: number, path: string) => ({ id, path, filename: path.split(/[\\/]/).pop()! });
  const ids = (list: { id: number }[]) => list.map((i) => i.id);

  it(".partN.rar: alle Teile, egal wie geschrieben, in der richtigen Reihenfolge", () => {
    const list = [at(1, "D:\\A\\Film.part10.rar"), at(2, "D:\\A\\film.PART02.rar"), at(3, "d:/a/Film.part1.rar"), at(4, "D:\\A\\Film 2.part1.rar")];
    expect(ids(archiveParts(list[0], list))).toEqual([3, 2, 1]);
    expect(ids(archiveParts(list[3], list))).toEqual([4]);
  });
  it(".rar mit .r00, .r01 … .s00", () => {
    const list = [at(1, "D:/x.r01"), at(2, "D:/x.rar"), at(3, "D:/x.s00"), at(4, "D:/x.r00"), at(5, "D:/x.part1.rar"), at(6, "D:/x.zip")];
    expect(ids(archiveParts(list[0], list))).toEqual([2, 4, 1, 3]);
    expect(ids(archiveParts(list[1], list))).toEqual([2, 4, 1, 3]);
    expect(ids(archiveParts(list[4], list))).toEqual([5]);
  });
  it(".7z.001 und .zip.001 sind verschiedene Archive", () => {
    const list = [at(1, "D:/x.7z.002"), at(2, "D:/x.7z.001"), at(3, "D:/x.zip.001"), at(4, "D:/x.7z")];
    expect(ids(archiveParts(list[0], list))).toEqual([2, 1]);
  });
  it("andere Ordner bleiben getrennt", () => {
    const list = [at(1, "D:/A/x.part1.rar"), at(2, "D:/A/x.part2.rar"), at(3, "D:/B/x.part1.rar")];
    expect(ids(archiveParts(list[1], list))).toEqual([1, 2]);
  });
  it("kein Archivteil: leer", () => {
    for (const p of ["D:/a.mkv", "D:/a.zip", "D:/a.7z", "D:/a.001", "D:/r00"]) expect(archiveParts(at(1, p), [at(1, p)])).toEqual([]);
  });
});

describe("alte ZIP-Reihen (.z01 … .zip)", () => {
  const at = (id: number, filename: string, state: DlState = "done") => ({ id, state, filename, path: `D:/${filename}` });
  const ids = (list: { id: number }[]) => list.map((i) => i.id);

  it("die .zip zählt als Teil 1, denn sie wird geöffnet", () => {
    const list = [at(1, "x.z02"), at(2, "X.zip"), at(3, "x.Z01"), at(4, "x.zip.001"), at(5, "y.zip")];
    for (const i of [0, 1, 2]) expect(ids(archiveParts(list[i], list))).toEqual([2, 3, 1]);
    expect(ids(archiveParts(list[3], list))).toEqual([4]);
    expect(archiveParts(list[4], list)).toEqual([]);
  });
  it("Entpacken erst, wenn auch die .z01 fertig ist", () => {
    const zip = at(1, "x.zip"), part = at(2, "x.z01", "running");
    expect(archiveToOffer(zip, [zip, part])).toBeNull();
    const done = at(2, "x.z01");
    expect(archiveToOffer(done, [zip, done])).toBe(zip);
  });
  it("dieselbe .zip doppelt bleibt ein einzelnes Archiv", () => {
    const list = [at(1, "x.zip"), at(2, "x.zip", "running")];
    expect(archiveParts(list[0], list)).toEqual([]);
    expect(archiveToOffer(list[0], list)).toBe(list[0]);
  });
});

describe("archiveKey", () => {
  it("Name ohne Teilnummer in der Schreibweise des Originals", () => {
    const names = ["Film.Part07.RAR", "X.7z.001", "x.rar", "x.R00", "x.z01", "x.zip", "a.mkv", "a.001"];
    expect(names.map((filename) => archiveKey({ filename })?.name)).toEqual(["Film.RAR", "X.7z", "x.rar", "x.rar", "x.zip", "x.zip", undefined, undefined]);
  });
});

describe("archivePick", () => {
  it("nennt die Zahl der Teile und sagt, wenn welche ausgeblendet sind", () => {
    expect(archivePick(24, 24)).toBe("Ganzes Archiv auswählen (24 Teile)");
    expect(archivePick(5, 24)).toBe("Sichtbare Teile auswählen (5 von 24)");
    expect(archivePick(1, 24)).toBeNull();
    expect(archivePick(0, 0)).toBeNull();
  });
});

describe("archiveToOffer bei alten RAR-Reihen", () => {
  it("wartet auf .r00 und bietet dann die .rar an", () => {
    const main = it_(1, "done", "a.rar");
    expect(archiveToOffer(main, [main, it_(2, "running", "a.r00")])).toBeNull();
    const last = it_(2, "done", "a.r00");
    expect(archiveToOffer(last, [main, last])).toBe(main);
  });
  it(".7z.001 bietet Velo weiter nicht an", () => {
    const one = it_(1, "done", "a.7z.001");
    expect(archiveToOffer(one, [one])).toBeNull();
  });
});
