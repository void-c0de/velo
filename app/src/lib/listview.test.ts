import { describe, expect, it } from "vitest";
import { finishedText, matchesWords, nextSort, parseSort, queuePlaces, searchWords, sortItems, waitingText, type Sort } from "./listview";
import type { Item } from "./types";

const it_ = (id: number, p: Partial<Item> = {}): Item => ({
  id, url: `https://x.test/${id}`, filename: `${id}.bin`, path: `D:\\Filme\\${id}.bin`, size: 100, done: 0, state: "queued",
  error: null, resumable: true, category: null, created_at: 0, ...p,
});
const ids = (list: Item[], sort: Sort) => sortItems(list, sort).map((i) => i.id);
const by = (key: Sort["key"], reverse = false): Sort => ({ key, reverse });

describe("Suche", () => {
  const film = it_(1, { filename: "Großer.Film.2026.mkv", url: "https://pixeldrain.com/u/ab12", path: "D:\\Serien\\Staffel 2\\Großer.Film.2026.mkv" });
  const hit = (q: string) => matchesWords(film, searchWords(q));
  it("mehrere Wörter in beliebiger Reihenfolge", () => {
    expect(hit("2026 film")).toBe(true);
    expect(hit("  FILM   großer ")).toBe(true);
    expect(hit("film 2025")).toBe(false);
  });
  it("sucht auch in Adresse und Ordner", () => {
    expect(hit("pixeldrain")).toBe(true);
    expect(hit("staffel film pixeldrain")).toBe(true);
  });
  it("leere Suche trifft alles", () => {
    expect(hit("   ")).toBe(true);
  });
  it("Wörter greifen nicht über Name und Adresse hinweg", () => {
    expect(hit("mkvhttps")).toBe(false);
  });
  it("findet Umlaute auch in zerlegter Schreibweise", () => {
    expect(matchesWords(it_(2, { filename: "Müll.zip".normalize("NFD") }), searchWords("müll"))).toBe(true);
  });
});

describe("Sortierung Warteschlange", () => {
  it("Laufende, dann Unfertige nach Platz, dann zuletzt Fertige", () => {
    const list = [
      it_(7, { state: "done", finished_at: 50 }),
      it_(6, { state: "done", finished_at: 90 }),
      it_(5, { state: "running", position: 5 }),
      it_(4, { state: "paused", position: 2 }),
      it_(3, { state: "queued", position: 3 }),
      it_(2, { state: "failed", position: 1 }),
      it_(1, { state: "running", position: 4 }),
    ];
    expect(ids(list, by("queue"))).toEqual([1, 5, 2, 4, 3, 6, 7]);
  });
  it("ohne Platz zählt die Reihenfolge des Hinzufügens, hinter allen mit Platz", () => {
    expect(ids([it_(3), it_(2), it_(9, { position: 7 }), it_(1, { position: null })], by("queue"))).toEqual([9, 1, 2, 3]);
  });
  it("fertig ohne Zeitpunkt steht ganz unten", () => {
    expect(ids([it_(3, { state: "done" }), it_(2, { state: "done", finished_at: 5 }), it_(4, { state: "done" })], by("queue"))).toEqual([2, 4, 3]);
  });
  it("verändert die übergebene Liste nicht", () => {
    const list = [it_(2, { position: 2 }), it_(1, { position: 1 })];
    sortItems(list, by("queue"));
    expect(list.map((i) => i.id)).toEqual([2, 1]);
  });
});

describe("andere Sortierungen", () => {
  it("Hinzugefügt: neueste zuerst, umgedreht älteste", () => {
    const list = [it_(1, { created_at: 10 }), it_(2, { created_at: 30 }), it_(3, { created_at: 30 })];
    expect(ids(list, by("added"))).toEqual([3, 2, 1]);
    expect(ids(list, by("added", true))).toEqual([1, 2, 3]);
  });
  it("Name: Teil 2 vor Teil 10, Umlaute richtig, Groß/Klein egal", () => {
    const list = ["zebra", "film.part10.rar", "Äpfel", "Film.part2.rar", "banane"].map((filename, i) => it_(i + 1, { filename }));
    expect(ids(list, by("name"))).toEqual([3, 5, 4, 2, 1]);
    expect(ids(list, by("name", true))).toEqual([1, 2, 4, 5, 3]);
  });
  it("Größe: größte zuerst, unbekannte immer unten", () => {
    const list = [it_(1, { size: null }), it_(2, { size: 5 }), it_(3, { size: 50 })];
    expect(ids(list, by("size"))).toEqual([3, 2, 1]);
    expect(ids(list, by("size", true))).toEqual([2, 3, 1]);
  });
  it("Status: läuft, wartet, pausiert, Fehler, fertig; innen nach Platz", () => {
    const list = [
      it_(1, { state: "done" }), it_(2, { state: "failed" }), it_(3, { state: "paused" }),
      it_(4, { state: "queued", position: 9 }), it_(5, { state: "queued", position: 8 }), it_(6, { state: "running" }),
    ];
    expect(ids(list, by("state"))).toEqual([6, 5, 4, 3, 2, 1]);
    expect(ids(list, by("state", true))).toEqual([1, 2, 3, 5, 4, 6]);
  });
  it("Fertig seit: zuletzt fertig zuerst, Unfertige immer unten nach Platz", () => {
    const list = [
      it_(1, { position: 2 }), it_(2, { state: "done", finished_at: 5 }),
      it_(3, { state: "done", finished_at: 9 }), it_(4, { position: 1 }), it_(5, { state: "done" }),
      // Wird neu geladen: der alte Zeitpunkt zählt nicht
      it_(6, { state: "paused", position: 3, finished_at: 99 }),
    ];
    expect(ids(list, by("finished"))).toEqual([3, 2, 5, 4, 1, 6]);
    expect(ids(list, by("finished", true))).toEqual([2, 3, 5, 4, 1, 6]);
  });
});

describe("Sortierung wählen und merken", () => {
  it("nochmal wählen dreht, eine andere beginnt von vorn", () => {
    expect(nextSort(by("name"), "name")).toEqual(by("name", true));
    expect(nextSort(by("name", true), "name")).toEqual(by("name"));
    expect(nextSort(by("name", true), "size")).toEqual(by("size"));
  });
  it("die Warteschlange lässt sich nicht drehen", () => {
    expect(nextSort(by("queue"), "queue")).toEqual(by("queue"));
  });
  it("gespeicherte Wahl lesen, Unsinn ergibt die Warteschlange", () => {
    expect(parseSort(JSON.stringify(by("size", true)))).toEqual(by("size", true));
    for (const raw of [null, "", "{", "null", "[]", '{"key":"toString"}', '{"key":"quatsch","reverse":true}']) expect(parseSort(raw)).toEqual(by("queue"));
    expect(parseSort('{"key":"queue","reverse":true}')).toEqual(by("queue"));
  });
});

describe("queuePlaces", () => {
  it("zählt nur Wartende ohne Termin und ohne Hoster-Wartezeit", () => {
    const list = [
      it_(1, { position: 6 }), it_(2, { position: 1, scheduled_at: 200 }), it_(3, { position: 2, retry_at: 200 }),
      it_(4, { position: 3 }), it_(5, { position: 4, state: "paused" }), it_(6, { position: 5, state: "running" }),
      it_(7, { position: 7, retry_at: 100, scheduled_at: 50 }),
    ];
    expect([...queuePlaces(list, 100)]).toEqual([[4, 1], [1, 2], [7, 3]]);
  });
});

describe("waitingText", () => {
  const opts = { place: 3, blocked: null, now: 100 };
  it("nennt den Platz", () => {
    expect(waitingText(it_(1), opts)).toBe("Wartet · Platz 3");
    expect(waitingText(it_(1), { ...opts, place: undefined })).toBe("Wartet …");
  });
  it("Termin und Hoster-Wartezeit behalten ihren Text, auch ohne VPN", () => {
    const when = new Date(200_000).toLocaleString("de-DE");
    expect(waitingText(it_(1, { scheduled_at: 200 }), opts)).toBe(`Start geplant für ${when}`);
    expect(waitingText(it_(1, { retry_at: 200, scheduled_at: 150 }), { ...opts, blocked: "Mullvad" })).toBe(`Hoster-Wartezeit bis ${when}`);
  });
  it("ist der Server ausgelastet, steht der Grund dort und nicht nur eine Uhrzeit", () => {
    const busy = "Der Server ist gerade ausgelastet. Velo versucht es von selbst weiter.";
    expect(waitingText(it_(1, { retry_at: 200, error: busy }), opts)).toBe(busy);
    const when = new Date(300_000).toLocaleString("de-DE");
    expect(waitingText(it_(1, { retry_at: 200, scheduled_at: 300, error: busy }), opts)).toBe(`Start geplant für ${when}`);
  });
  it("abgelaufene Termine zählen nicht mehr", () => {
    expect(waitingText(it_(1, { scheduled_at: 99 }), opts)).toBe("Wartet · Platz 3");
  });
  it("ohne VPN steht dort, worauf gewartet wird", () => {
    expect(waitingText(it_(1, { error: "x" }), { ...opts, blocked: "Mullvad" })).toBe("Wartet auf „Mullvad“");
  });
  it("ein Grund vom Kern geht vor dem Platz", () => {
    expect(waitingText(it_(1, { error: "Server lehnt ab" }), opts)).toBe("Server lehnt ab");
  });
});

describe("finishedText", () => {
  const at = (y: number, m: number, d: number, h = 14, min = 32) => new Date(y, m - 1, d, h, min).getTime() / 1000;
  const now = at(2026, 12, 20, 18, 0);
  it("heute, gestern, dieses Jahr, früher", () => {
    expect(finishedText(at(2026, 12, 20), now)).toBe("heute 14:32");
    expect(finishedText(at(2026, 12, 19, 23, 59), now)).toBe("gestern 23:59");
    expect(finishedText(at(2026, 3, 5, 9, 5), now)).toBe("05.03. 09:05");
    expect(finishedText(at(2025, 12, 20), now)).toBe("20.12.2025");
  });
  it("gestern stimmt auch am Monatsanfang", () => {
    expect(finishedText(at(2026, 2, 28), at(2026, 3, 1, 0, 1))).toBe("gestern 14:32");
  });
});
