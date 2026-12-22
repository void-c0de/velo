import { describe, expect, it } from "vitest";
import { dropIndex, dropZone } from "./drag";
import { sortItems, SORTS, type Sort } from "./listview";
import { applyMove, type Move } from "./order";
import { arrange, dropRows, firstWaiting, indexPacks, packBytes, packCounts, packState, packSpeed, packText, parsePacks, planRowDrop, planRows, possibleMoves, snapSlot, toRows, type PackIndex } from "./packs";
import type { DlState, Item } from "./types";

const it_ = (id: number, filename: string, p: Partial<Item> = {}): Item => ({
  id, url: `https://x.test/${id}`, filename, path: `D:\\A\\${filename}`, size: 100, done: 0, state: "queued",
  error: null, resumable: true, category: null, created_at: 0, position: id, ...p,
});
/** Einträge aus Namen: „a1“ ist Teil 1 von a, „x“ ist einzeln. Die Nummer ist die Stelle ab 1. */
const make = (...names: string[]) => names.map((n, i) => it_(i + 1, /\d$/.test(n) ? `${n.slice(0, -1)}.part${n.at(-1)}.rar` : `${n}.bin`));
const index = (items: Item[]): PackIndex => {
  const known = new Map<string, number>();
  return indexPacks(items, (key) => known.get(key) ?? (known.set(key, -known.size - 1), -known.size));
};
const by = (key: Sort["key"], reverse = false): Sort => ({ key, reverse });
const ids = (list: { id: number }[]) => list.map((i) => i.id);

describe("indexPacks", () => {
  it("ab zwei Teilen, mit dem Namen ohne Teilnummer", () => {
    const map = index([it_(1, "Film.part1.rar"), it_(2, "film.PART02.rar"), it_(3, "b.part1.rar"), it_(4, "c.mkv")]);
    expect([...map.keys()]).toEqual([1, 2]);
    expect(map.get(1)).toMatchObject({ id: -1, name: "Film.rar", total: 2 });
    expect(map.get(2)).toBe(map.get(1));
  });
  it("andere Ordner und andere Archive bleiben getrennt", () => {
    const map = index([
      it_(1, "a.part1.rar"), it_(2, "a.part2.rar"), it_(3, "a.part1.rar", { path: "D:/B/a.part1.rar" }), it_(4, "a.part2.rar", { path: "D:/B/a.part2.rar" }),
      it_(5, "a.7z.001"), it_(6, "a.7z.002"), it_(7, "a.zip"), it_(8, "a.z01"), it_(9, "a.rar"), it_(10, "a.r00"),
    ]);
    expect([...map].map(([id, p]) => [id, p.id])).toEqual([[1, -1], [2, -1], [3, -2], [4, -2], [5, -3], [6, -3], [7, -4], [8, -4], [9, -5], [10, -5]]);
    expect([5, 7, 9].map((id) => map.get(id)!.name)).toEqual(["a.7z", "a.zip", "a.rar"]);
  });
  it("dieselbe .zip zweimal ist kein mehrteiliges Archiv", () => {
    expect(index([it_(1, "a.zip"), it_(2, "a.zip")]).size).toBe(0);
  });
});

describe("arrange", () => {
  it("ohne Pakete genau wie sortItems, in jeder Sortierung", () => {
    const list = [it_(1, "c", { size: 5 }), it_(2, "a", { state: "done", finished_at: 3 }), it_(3, "b", { state: "running", size: null })];
    for (const { key } of SORTS) for (const reverse of [false, true]) expect(ids(arrange(list, by(key, reverse), index(list)))).toEqual(ids(sortItems(list, by(key, reverse))));
  });
  it("Teile stehen in jeder Sortierung zusammen, keiner geht verloren", () => {
    const states: DlState[] = ["done", "running", "queued", "failed", "paused"];
    const list = make("a1", "x", "b1", "a2", "y", "b2", "a3", "z").map((i, n) => ({ ...i, state: states[n % 5], size: n * 7, created_at: n % 3, finished_at: n % 5 ? null : n }));
    const map = index(list);
    for (const { key } of SORTS) {
      for (const reverse of [false, true]) {
        const out = arrange(list, by(key, reverse), map);
        expect(ids(out).sort()).toEqual(ids(list));
        const runs = out.map((i) => map.get(i.id)?.id ?? i.id).filter((x, i, all) => x !== all[i - 1]);
        expect(runs).toHaveLength(5);
      }
    }
  });
  it("Warteschlange: am Platz des vordersten Unfertigen, laufende Pakete oben", () => {
    const list = make("x", "a1", "y", "a2", "z");
    expect(ids(arrange(list, by("queue"), index(list)))).toEqual([1, 2, 4, 3, 5]);
    list[1].state = "done";
    expect(ids(arrange(list, by("queue"), index(list)))).toEqual([1, 3, 4, 2, 5]);
    list[3].state = "running";
    expect(ids(arrange(list, by("queue"), index(list)))).toEqual([4, 2, 1, 3, 5]);
  });
  it("Größe: die Summe zählt, unbekannte Pakete unten", () => {
    const list = make("x", "a1", "a2", "b1", "b2");
    [150, 100, 100, null, null].forEach((size, i) => (list[i].size = size));
    expect(ids(arrange(list, by("size"), index(list)))).toEqual([2, 3, 1, 4, 5]);
    expect(ids(arrange(list, by("size", true), index(list)))).toEqual([1, 2, 3, 4, 5]);
  });
  it("Name: innen nach Teilnummer, auch umgedreht und bei .rar vor .r00", () => {
    const list = [it_(1, "a.r00"), it_(2, "b.bin"), it_(3, "a.r01"), it_(4, "a.rar")];
    expect(ids(arrange(list, by("name"), index(list)))).toEqual([4, 1, 3, 2]);
    expect(ids(arrange(list, by("name", true), index(list)))).toEqual([2, 3, 1, 4]);
  });
  it("liest die Größe nur, wenn danach sortiert wird", () => {
    let reads = 0;
    const list = make("a1", "a2", "x").map((i) => Object.defineProperty(i, "size", { get: () => (reads++, 1) }));
    arrange(list, by("queue"), index(list));
    expect(reads).toBe(0);
  });
});

describe("toRows", () => {
  const list = make("x", "a1", "a2", "y");
  const map = index(list);
  it("zugeklappt eine Zeile, aufgeklappt mit eingerückten Teilen", () => {
    const shut = toRows(list, map, new Set());
    expect(ids(shut)).toEqual([1, -1, 4]);
    expect(shut[1]).toMatchObject({ open: false, pack: { name: "a.rar", total: 2 } });
    const open = toRows(list, map, new Set([map.get(2)!.key]));
    expect(ids(open)).toEqual([1, -1, 2, 3, 4]);
    expect(open.map((r) => !r.pack && r.child)).toEqual([false, false, true, true, false]);
  });
  it("nur ein sichtbarer Teil bleibt eine Paketzeile", () => {
    const [row] = toRows([list[2]], map, new Set());
    expect(row.pack && [ids(row.pack.parts), row.pack.total]).toEqual([[3], 2]);
  });
  it("liegen Teile auseinander, gibt es trotzdem nur eine Zeile", () => {
    expect(ids(toRows([list[1], list[0], list[2]], map, new Set()))).toEqual([-1, 1]);
  });
});

describe("Stand eines Pakets", () => {
  const part = (id: number, state: DlState, done: number, size: number | null = 100) => ({ id, state, done, size });
  const never = () => false;
  const packStats = (parts: ReturnType<typeof part>[], live: Parameters<typeof packSpeed>[1], isMissing: (i: { id: number }) => boolean) =>
    ({ ...packCounts(parts, isMissing), ...packBytes(parts), speed: packSpeed(parts, live) });
  it("Zustand: läuft vor wartet vor Fehler vor pausiert vor fertig", () => {
    const order: DlState[] = ["running", "queued", "failed", "paused", "done"];
    order.forEach((state, i) => expect(packState(order.slice(i).reverse().map((s) => ({ state: s })))).toBe(state));
  });
  it("zählt Fehler auch neben Laufenden", () => {
    const s = packStats([part(1, "running", 50), part(2, "failed", 10), part(3, "done", 100), part(4, "paused", 0), part(5, "queued", 0)],
      { 1: { speed: 7 }, 4: { speed: 99 } }, (i) => i.id === 3);
    expect(s).toEqual({ count: 5, done: 1, failed: 1, missing: 1, pausable: 2, resumable: 2, loaded: 160, size: 500, unknown: 0, rest: 150, pct: 32, speed: 7 });
  });
  it("wartet ein Teil auf einen frischen Link, lässt sich das Paket anhalten", () => {
    const waits = { ...part(1, "paused", 50), error: "Der Link ist abgelaufen. Velo wartet auf einen frischen aus dem Browser." };
    expect(packCounts([waits, part(2, "paused", 0), part(3, "done", 100)], never)).toMatchObject({ pausable: 1, resumable: 2 });
  });
  it("unbekannte Größe: Mittel der Teile und keine Restzeit", () => {
    const s = packStats([part(1, "done", 80, null), part(2, "running", 50), part(3, "queued", 0, null)], {}, never);
    expect([s.loaded, s.size, s.unknown, s.rest, s.pct]).toEqual([130, 180, 1, null, 50]);
  });
  it("Pausiertes zählt nicht zur Restzeit, auch nicht ohne Größe", () => {
    expect(packStats([part(1, "paused", 0, null), part(2, "running", 40)], {}, never).rest).toBe(60);
  });
  it("100 % erst, wenn alles fertig ist", () => {
    expect(packStats([part(1, "done", 100), part(2, "running", 100)], {}, never).pct).toBeLessThan(100);
    expect(packStats([part(1, "done", 100), part(2, "done", 0, 0)], {}, never).pct).toBe(100);
    expect(packStats([part(1, "queued", 0, 0), part(2, "queued", 0, 0)], {}, never).pct).toBe(0);
  });
});

describe("planRows", () => {
  const after = (names: string[], wanted: number[], to: Move, visible?: number[]) => {
    const items = make(...names), order = ids(items);
    const packs = toRows(items.filter((i) => !visible || visible.includes(i.id)), index(items), new Set()).flatMap((r) => (r.pack ? [ids(r.pack.parts)] : []));
    const plan = planRows(order, visible ?? order, wanted, to, packs);
    return plan && applyMove(order, plan.ids, plan.before);
  };
  it("ein Schritt geht am ganzen Nachbarpaket vorbei", () => {
    expect(after(["x", "a1", "a2", "y"], [1], "down")).toEqual([2, 3, 1, 4]);
    expect(after(["x", "a1", "a2", "y"], [4], "up")).toEqual([1, 4, 2, 3]);
    expect(after(["x", "a1", "a2"], [1], "down")).toEqual([2, 3, 1]);
  });
  it("ein Paket wandert als Block, auch an einem anderen vorbei", () => {
    expect(after(["a1", "a2", "b1", "b2", "x"], [1, 2], "down")).toEqual([3, 4, 1, 2, 5]);
    expect(after(["a1", "a2", "b1", "b2", "x"], [3, 4], "up")).toEqual([3, 4, 1, 2, 5]);
    expect(after(["a1", "a2", "x"], [1, 2], "up")).toBeNull();
    expect(after(["x", "a1", "a2"], [2, 3], "bottom")).toBeNull();
  });
  it("verstreute Teile rücken zusammen", () => {
    expect(after(["a1", "x", "a2", "y"], [1, 3], "down")).toEqual([2, 1, 3, 4]);
    expect(after(["y", "a1", "x", "a2"], [1], "down")).toEqual([2, 1, 3, 4]);
  });
  it("ein einzelner Teil bleibt in seinem Paket", () => {
    const list = ["x", "a1", "a2", "a3", "y"];
    expect(after(list, [2], "bottom")).toEqual([1, 3, 4, 2, 5]);
    expect(after(list, [4], "top")).toEqual([1, 4, 2, 3, 5]);
    expect(after(list, [2], "up")).toBeNull();
    expect(after(list, [4], "down")).toBeNull();
    expect(after(list, [2, 3], "down")).toEqual([1, 4, 2, 3, 5]);
  });
  it("ein ladendes Paket steht oben: Schritte gehen an seinen wartenden Teilen vorbei", () => {
    // Teil 1 lädt. Warteschlange: x, a2, y. Die Liste zeigt Paket, x, y.
    const step = (wanted: number[], to: Move, order = [1, 3, 4]) => {
      const plan = planRows(order, [2, 3, 1, 4], wanted, to, [[2, 3]], new Set([3]));
      return plan && applyMove(order, plan.ids, plan.before);
    };
    expect(step([4], "up")).toEqual([4, 1, 3]);
    expect(step([1], "up")).toBeNull();
    expect(step([1], "down")).toEqual([3, 4, 1]);
    expect(step([4], "down", [1, 4, 3])).toBeNull();
    // Ganz nach oben heißt weiter: startet als Nächstes
    expect(step([1], "top", [3, 1, 4])).toEqual([1, 3, 4]);
    // Seine eigenen wartenden Teile lassen sich verschieben
    expect(step([3], "up")).toEqual([3, 1, 4]);
  });
  it("in einem ladenden Paket lassen sich die wartenden Teile ordnen", () => {
    expect(planRows([2, 3, 4], [1, 2, 3, 4], [4], "up", [[1, 2, 3, 4]], new Set([2, 3, 4]))).toEqual({ ids: [4], before: 3 });
  });
  it("possibleMoves nennt nur, was etwas ändert", () => {
    const all = [1, 2, 3, 4, 5];
    expect(possibleMoves(all, all, [1], [])).toEqual(["down", "bottom"]);
    expect(possibleMoves(all, all, [3], [])).toEqual(["top", "up", "down", "bottom"]);
    expect(possibleMoves([1], [1], [1], [])).toEqual([]);
    expect(possibleMoves(all, all, [2, 3], [[2, 3], [4, 5]])).toEqual(["top", "up", "down", "bottom"]);
    expect(possibleMoves(all, all, [2], [[2, 3], [4, 5]])).toEqual(["down", "bottom"]);
  });
  it("nichts davon in der Warteschlange: nichts zu tun", () => {
    expect(planRows([1, 2], [1, 2], [9], "up", [[1, 2]])).toBeNull();
  });
});

describe("Ziehen über Pakete", () => {
  /** Loslassen bei Zeilenhöhe `y` (in Zeilen), `open`: aufgeklappte Pakete */
  const drop = (names: string[], wanted: number[], y: number, open: string[] = []) => {
    const items = make(...names), order = ids(items), map = index(items);
    const keys = new Set([...map.values()].filter((p) => open.includes(p.name[0])).map((p) => p.key));
    const rows = toRows(items, map, keys);
    const { anchors, list } = dropRows(rows, order, wanted);
    const zone = dropZone(anchors, new Set(list));
    if (!zone) return "keine Lücke";
    const plan = planRowDrop(rows, order, wanted, dropIndex(y, 1, zone));
    return plan && applyMove(order, plan.ids, plan.before);
  };
  it("vor und hinter ein zugeklapptes Paket", () => {
    expect(drop(["x", "a1", "a2", "y"], [4], 1)).toEqual([1, 4, 2, 3]);
    expect(drop(["x", "a1", "a2", "y"], [1], 2)).toEqual([2, 3, 1, 4]);
    expect(drop(["x", "a1", "a2"], [1], 2)).toEqual([2, 3, 1]);
  });
  it("nie mitten in ein aufgeklapptes fremdes Paket", () => {
    // Zeilen: x, Kopf, a1, a2, a3, y
    const list = ["x", "a1", "a2", "a3", "y"];
    expect(drop(list, [5], 2, ["a"])).toEqual([1, 5, 2, 3, 4]);
    expect(drop(list, [1], 4, ["a"])).toEqual([2, 3, 4, 1, 5]);
    expect(drop(["x", "a1", "a2"], [1], 9, ["a"])).toEqual([2, 3, 1]);
  });
  it("ein Paket wandert als Block und fällt nicht in sich selbst", () => {
    expect(drop(["a1", "a2", "x", "y"], [1, 2], 2)).toEqual([3, 1, 2, 4]);
    expect(drop(["a1", "a2", "x"], [1, 2], 2, ["a"])).toBeNull();
    expect(drop(["a1", "a2", "b1", "b2"], [3, 4], 0, ["a", "b"])).toEqual([3, 4, 1, 2]);
  });
  it("verstreute Teile kommen alle mit", () => {
    expect(drop(["x", "a1", "y", "a2", "z"], [2, 4], 3)).toEqual([1, 3, 2, 4, 5]);
  });
  it("ein einzelner Teil bleibt in seinem Paket", () => {
    const list = ["x", "a1", "a2", "a3", "y"];
    expect(drop(list, [2], 9, ["a"])).toEqual([1, 3, 4, 2, 5]);
    expect(drop(list, [4], 0, ["a"])).toEqual([1, 4, 2, 3, 5]);
    expect(drop(list, [2], 4, ["a"])).toEqual([1, 3, 2, 4, 5]);
    expect(drop(list, [2], 1)).toBe("keine Lücke");
  });
  it("ein ladendes Paket ist kein Ziel, auch aufgeklappt nicht", () => {
    const [x, a1, a2, y] = make("x", "a1", "a2", "y");
    a1.state = "running";
    const list = [x, a1, a2, y], map = index(list), order = [1, 3, 4];
    for (const open of [new Set<string>(), new Set([map.get(2)!.key])]) {
      const rows = toRows([a1, a2, x, y], map, open);
      const { anchors, list: queue } = dropRows(rows, order, [4]);
      const first = rows.length - 2;
      expect(dropZone(anchors, new Set(queue))).toEqual([first, first + 2]);
      for (const slot of [0, first]) {
        const plan = planRowDrop(rows, order, [4], slot)!;
        expect(applyMove(order, plan.ids, plan.before)).toEqual([4, 1, 3]);
      }
      // seine wartenden Teile selbst schon
      expect(planRowDrop(rows, order, [3], rows.length)).toEqual({ ids: [3], before: null });
    }
  });
  it("snapSlot nimmt die nähere Kante", () => {
    const anchors = [1, 2, 2, 2, 2, 5];
    expect([0, 1, 2, 3, 4, 5, 6].map((s) => snapSlot(s, anchors))).toEqual([0, 1, 1, 5, 5, 5, 6]);
  });
});

describe("parsePacks", () => {
  it("liest die gespeicherte Wahl, Unsinn ergibt den Standard", () => {
    expect(parsePacks('{"on":false,"open":["d:/a/x"]}')).toEqual({ on: false, open: ["d:/a/x"] });
    for (const raw of [null, "", "{", "null", "[]", "7", '{"on":"nein","open":"x"}']) expect(parsePacks(raw)).toEqual({ on: true, open: [] });
    expect(parsePacks('{"open":["a",3,null]}')).toEqual({ on: true, open: ["a"] });
  });
});

describe("Text der Paketzeile", () => {
  const GB = 1024 ** 3;
  const part = (id: number, state: Item["state"], x: Partial<Item> = {}): Item => ({
    id, url: "", filename: `f.part${id}.rar`, path: "", size: GB, done: state === "done" ? GB : 0, state,
    error: null, resumable: true, category: null, created_at: 0, position: id, ...x,
  });
  const text = (parts: Item[], { total = parts.length, speed = 0, waiting = "", gone = 0 } = {}) =>
    packText(packState(parts), packCounts(parts, (i) => i.id <= gone), packBytes(parts), { total, speed, waiting, finished: parts.map((i) => i.finished_at), clock: 0 });

  it("nennt je Zustand, was zählt", () => {
    expect(text([part(1, "done"), part(2, "running", { done: GB / 2 })], { speed: GB / 120 })).toBe("1 von 2 fertig · 1,50 GB von 2,00 GB · noch 1 min");
    expect(text([part(1, "done"), part(2, "queued")], { waiting: "Wartet · Platz 3" })).toBe("1 von 2 fertig · Wartet · Platz 3");
    expect(text([part(1, "done"), part(2, "paused")])).toBe("Pausiert · 1 von 2 fertig · 1,00 GB von 2,00 GB");
    expect(text([part(1, "done"), part(2, "failed")])).toBe("1 von 2 fertig · 1,00 GB von 2,00 GB");
    expect(text([part(1, "done"), part(2, "done")])).toBe("2 Teile · 2,00 GB");
    expect(text([part(1, "done"), part(2, "done")], { gone: 1 })).toBe("1 Datei nicht mehr da");
  });
  it("sagt, dass Teile ausgeblendet oder Größen unbekannt sind", () => {
    expect(text([part(1, "done")], { total: 40 })).toBe("1 von 40 Teilen sichtbar · 1,00 GB");
    expect(text([part(1, "paused"), part(2, "paused", { size: null })])).toBe("Pausiert · 0 von 2 fertig · 0 B von mind. 1,00 GB");
    expect(text([part(1, "running", { size: null })], { speed: 9 })).toBe("0 von 1 fertig · 0 B von –");
  });
  it("wartet: der Teil mit dem vordersten Platz", () => {
    const parts = [part(1, "done"), part(2, "queued"), part(3, "queued"), part(4, "queued")];
    expect(firstWaiting(parts, new Map([[3, 7], [4, 2]]))?.id).toBe(4);
    expect(firstWaiting(parts, new Map())?.id).toBe(2);
    expect(firstWaiting([part(1, "done")], new Map())).toBeNull();
  });
});
