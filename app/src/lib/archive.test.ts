import { afterEach, describe, expect, it } from "vitest";
import { byUrgency, hasNew, jobText, lookedAt, NO_FINDINGS, partStates, problemText, reloadPlan, tested } from "./archive";
import { i18n } from "./i18n.svelte";
import type { ArchiveJob, ArchiveTest, Item, PartProblem } from "./types";

const part = (id: number | null, kind: PartProblem["kind"], detail: string | null = null): PartProblem => ({ id, name: `a.part${id}.rar`, kind, detail });

describe("Archivteile", () => {
  afterEach(() => void (i18n.lang = "de"));

  it("sagt bei jedem Teil, was nicht stimmt", () => {
    expect(problemText(part(2, "same", "a.part1.rar"))).toBe("gleicher Inhalt wie a.part1.rar");
    expect(problemText(part(2, "other", "60"))).toBe("enthält in Wahrheit Teil 60");
    expect(problemText(part(null, "missing"))).toBe("fehlt");
    i18n.lang = "en";
    expect(problemText(part(2, "other", "60"))).toBe("actually contains part 60");
  });

  it("lädt genau die betroffenen Teile, Angehaltenes geht weiter", () => {
    const all = [part(1, "size"), part(2, "stopped"), part(3, "loading"), part(null, "missing"), part(5, "missing"), part(6, "suspect")];
    expect(reloadPlan(all)).toEqual({ again: [1, 5, 6], resume: [2] });
    expect(reloadPlan([])).toEqual({ again: [], resume: [] });
  });

  it("fragt nur bei neuen Problemen noch einmal nach", () => {
    expect(hasNew([part(1, "damaged")], [part(1, "size")])).toBe(false);
    expect(hasNew([part(1, "damaged")], [part(1, "size"), part(2, "size")])).toBe(true);
    expect(hasNew([], [])).toBe(false);
    // Derselbe Teil, aber etwas anderes: Der geladene Teil hat die falsche Größe
    expect(hasNew([part(3, "loading")], [part(3, "size")])).toBe(true);
    expect(hasNew([part(3, "other", "4")], [part(3, "other", "5")])).toBe(true);
    expect(hasNew([part(3, "loading")], [part(3, "loading")])).toBe(false);
    expect(hasNew([part(3, "loading")], [])).toBe(false);
  });

  it("zeigt immer den neuen Stand der Teile", () => {
    let now = lookedAt(NO_FINDINGS, 3, [part(2, "loading"), part(3, "loading")]);
    expect(now).toMatchObject({ parts: 3, problems: [part(2, "loading"), part(3, "loading")] });
    now = lookedAt(now, 3, [part(3, "size")]);
    expect(now.problems).toEqual([part(3, "size")]);
    expect(lookedAt(now, 3, []).problems).toEqual([]);
  });

  it("behält das Ergebnis der Prüfung nur, solange sich an den Teilen nichts ändert", () => {
    const result: ArchiveTest = { parts: 3, files: 2, damaged: ["film.mkv"], doubt: false, problems: [part(3, "loading"), part(2, "damaged")], look: [part(3, "loading")] };
    const now = tested(result);
    expect(now).toMatchObject({ parts: 3, problems: result.problems, result });
    expect(lookedAt(now, 3, [part(3, "loading")])).toBe(now);
    expect(lookedAt(now, 3, [])).toMatchObject({ problems: [], result: null });
    expect(lookedAt(now, 4, [part(3, "loading")]).result).toBeNull();
  });

  it("merkt, wenn ein Teil fertig wird, stehen bleibt oder dazukommt", () => {
    const row = (id: number, state: Item["state"], filename = `a.part${id}.rar`) => ({ id, state, filename, path: `C:/D/${filename}` });
    const before = partStates(1, [row(1, "done"), row(2, "running"), row(7, "running", "b.zip")]);
    expect(partStates(1, [row(1, "done"), row(2, "queued"), row(7, "done", "b.zip")])).toBe(before);
    expect(partStates(1, [row(1, "done"), row(2, "done")])).not.toBe(before);
    expect(partStates(1, [row(1, "done"), row(2, "failed")])).not.toBe(before);
    expect(partStates(1, [row(1, "done"), row(2, "running"), row(3, "done")])).not.toBe(before);
    expect(partStates(9, [])).toBe("");
  });
});

describe("Archive über der Liste", () => {
  afterEach(() => void (i18n.lang = "de"));
  const job = (status: ArchiveJob["status"], x: Partial<ArchiveJob> = {}): ArchiveJob => ({
    key: 1, id: 1, name: "a.zip", status, percent: 0, error: null, folder: null, note: null, ...x,
  });

  it("was den Nutzer braucht, steht oben, sonst bleibt die Reihenfolge", () => {
    const all = (["done", "waiting", "offered", "cleaning", "running", "problem", "password", "offered"] as const).map((s, key) => job(s, { key }));
    expect(byUrgency(all).map((j) => j.status)).toEqual(["password", "problem", "running", "cleaning", "offered", "offered", "waiting", "done"]);
    expect(byUrgency(all).filter((j) => j.status === "offered").map((j) => j.key)).toEqual([2, 7]);
    expect(all[0].status).toBe("done");
  });

  it("jeder Zustand hat seinen Text", () => {
    expect(jobText(job("offered"))).toBe("fertig geladen");
    expect(jobText(job("waiting"))).toBe("wartet");
    expect(jobText(job("running", { percent: 40 }))).toBe("Wird entpackt …");
    expect(jobText(job("running"), true)).toBe("Wird abgebrochen …");
    expect(jobText(job("cleaning"))).toBe("räumt auf …");
    expect(jobText(job("password", { error: "Das Passwort ist falsch oder das Archiv ist beschädigt." }))).toBe("Passwort nötig");
    expect(jobText(job("problem"))).toBe("Teile fehlen, laden noch oder sind beschädigt");
    expect(jobText(job("problem", { error: "Die Archivdatei fehlt." }))).toBe("Die Archivdatei fehlt.");
    expect(jobText(job("done"))).toBe("entpackt");
    expect(jobText(job("done", { note: "2 Archivteile blieben liegen." }))).toBe("entpackt · 2 Archivteile blieben liegen.");
    i18n.lang = "en";
    expect(jobText(job("done", { note: "2 Archivteile blieben liegen." }))).toBe("extracted · 2 archive parts were left in place.");
    expect(jobText(job("problem", { error: "Die Archivdatei fehlt." }))).toBe("The archive file is missing.");
  });
});
