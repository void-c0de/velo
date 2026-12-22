// Zustand der Oberfläche gegen ein nachgestelltes Backend.
import { beforeEach, describe, expect, it, vi } from "vitest";
import { applyMove, queueOrder } from "./order";
import type { Added, ArchiveJob, Item, Settings, Tick } from "./types";

type Args = Record<string, unknown>;
const api = vi.hoisted(() => ({
  handlers: {} as Record<string, (args: Record<string, unknown>) => unknown>,
  calls: [] as { cmd: string; args: Record<string, unknown> }[],
  events: {} as Record<string, (e: { payload: unknown }) => unknown>,
  channel: null as null | { onmessage: (t: unknown) => void },
}));

vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    onmessage = (_: unknown) => {};
    constructor() {
      api.channel = this;
    }
  },
  invoke: async (cmd: string, args: Args = {}) => {
    api.calls.push({ cmd, args });
    return api.handlers[cmd]?.(args);
  },
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, f: (e: { payload: unknown }) => unknown) => {
    api.events[name] = f;
    return () => {};
  },
}));

let rows: Item[] = [];
const item = (id: number, state: Item["state"], filename = `${id}.bin`): Item => ({
  id, url: `https://x.test/${id}`, filename, path: `C:/${filename}`, size: 100, done: 0, state,
  error: null, resumable: true, category: null, created_at: 0,
});
const settings: Settings = {
  download_dir: "C:/D", max_parallel: 4, connections: 8, interface: null,
  window_effect: "acrylic", autostart: true, auto_parallel: true, limit_bps: 0, keep_awake: true, notify: true, unpack: "ask", after_unpack: "keep",
};
const flush = async () => {
  for (let i = 0; i < 30; i++) await Promise.resolve();
};
/** Befehl, der erst auf Zuruf fertig wird */
function held() {
  let ok!: (v?: unknown) => void;
  let fail!: (e: unknown) => void;
  const p = new Promise((a, b) => ((ok = a), (fail = b)));
  return { p, ok, fail };
}
const count = (cmd: string) => api.calls.filter((c) => c.cmd === cmd).length;

async function load(list: Item[]) {
  rows = list;
  vi.resetModules();
  api.calls.length = 0;
  api.handlers = {
    list: () => rows.map((r) => ({ ...r })),
    get_settings: () => ({ ...settings }),
    set_settings: () => ({ interface: null, ip: null, blocked: false }),
    net_status: () => ({ interface: null, ip: null, blocked: false }),
    browser_jobs: () => [],
    archive_jobs: () => [],
    take_pending: () => [],
    take_clicknload: () => [],
    check_for_update: () => ({ current: "1", available: null }),
  };
  const { dl } = await import("./downloads.svelte");
  const { grabber } = await import("./linkgrabber.svelte");
  await dl.init();
  return { dl, grabber };
}

beforeEach(() => void vi.useFakeTimers());

describe("Pause und Start", () => {
  it("reagieren sofort, doppelte Klicks lösen nur einen Befehl aus", async () => {
    const { dl } = await load([item(1, "running")]);
    const h = held();
    api.handlers.pause = () => h.p;
    void dl.pause(1);
    void dl.pause(1);
    expect(dl.pending[1]).toBe("pause");
    await flush();
    expect(count("pause")).toBe(1);
    rows = [item(1, "paused")];
    h.ok();
    await flush();
    expect(dl.pending[1]).toBeUndefined();
    expect(dl.items[0].state).toBe("paused");
  });

  it("nach einem Fehler ist der Knopf wieder frei", async () => {
    const { dl } = await load([item(1, "paused")]);
    api.handlers.resume = () => Promise.reject("VPN fehlt");
    await dl.resume(1);
    expect(dl.pending[1]).toBeUndefined();
    expect(dl.starting[1]).toBeUndefined();
    expect(dl.toasts.map((t) => t.text)).toEqual(["VPN fehlt"]);
  });

  it("zeigt den Start, bis der Download wirklich läuft", async () => {
    const { dl } = await load([item(1, "queued")]);
    await dl.startNow(1);
    expect(dl.starting[1]).toBe(true);
    rows = [item(1, "running")];
    await dl.reload();
    expect(dl.starting[1]).toBeUndefined();
  });

  it("„Jetzt starten“ hebt einen eigenen Starttermin auf", async () => {
    const { dl } = await load([{ ...item(1, "queued"), scheduled_at: Date.now() / 1000 + 3600 }]);
    await dl.startNow(1);
    const cmds = api.calls.filter((c) => c.cmd === "schedule_download" || c.cmd === "resume");
    expect(cmds).toEqual([
      { cmd: "schedule_download", args: { id: 1, scheduledAt: null } },
      { cmd: "resume", args: { id: 1 } },
    ]);
  });
});

describe("Entfernen", () => {
  it("verschwindet sofort und kommt durch Ticks oder Listen von vorher nicht zurück", async () => {
    const { dl } = await load([item(1, "running"), item(2, "done")]);
    const h = held();
    api.handlers.remove_items = () => h.p;
    dl.selected = 1;
    void dl.removeItems([1], "keep");
    void dl.removeItems([1], "keep");
    expect(dl.items.map((i) => i.id)).toEqual([2]);
    expect(dl.selected).toBeNull();
    const t: Tick = { id: 1, state: "running", done: 5, total: 100, speed: 1, connections: 1, segments: null, error: null };
    api.channel!.onmessage([t]);
    await dl.reload();
    expect(dl.items.map((i) => i.id)).toEqual([2]);
    rows = [item(2, "done")];
    h.ok({ removed: [1], failed: [] });
    await flush();
    expect(dl.items.map((i) => i.id)).toEqual([2]);
    expect(api.calls.filter((c) => c.cmd === "remove_items")).toEqual([{ cmd: "remove_items", args: { ids: [1], files: "keep" } }]);
  });

  it("schlägt es fehl, kommt der Eintrag zurück", async () => {
    const { dl } = await load([item(1, "done")]);
    api.handlers.remove_items = () => Promise.reject("gesperrt");
    await dl.removeItems([1], "keep");
    expect(dl.items.map((i) => i.id)).toEqual([1]);
    expect(dl.toasts).toHaveLength(1);
  });

  it("geht auch, während noch pausiert wird", async () => {
    const { dl } = await load([item(1, "running")]);
    const h = held();
    api.handlers.pause = () => h.p;
    void dl.pause(1);
    void dl.removeItems([1], "keep");
    expect(dl.items).toHaveLength(0);
    await flush();
    expect(count("remove_items")).toBe(1);
    h.ok();
  });

  it("was nicht gelöscht werden konnte, bleibt stehen und nennt den Grund", async () => {
    const { dl } = await load([item(1, "done", "a.mkv"), item(2, "done", "b.mkv")]);
    api.handlers.remove_items = () => ((rows = [item(2, "done", "b.mkv")]), { removed: [1], failed: [{ id: 2, reason: "in Benutzung" }] });
    await dl.removeItems([1, 2], "trash");
    expect(dl.items.map((i) => i.id)).toEqual([2]);
    expect(dl.toasts.map((t) => [t.kind, t.text])).toEqual([["error", "Nicht entfernt: b.mkv. in Benutzung"]]);
  });
});

describe("Rückfrage vor dem Löschen", () => {
  const started = (id: number, state: Item["state"] = "paused") => ({ ...item(id, state), done: 50 });
  const sent = () => api.calls.filter((c) => c.cmd === "remove_items").map((c) => c.args);

  it("Fertiges und Leeres verschwindet sofort, die Datei bleibt", async () => {
    const { dl } = await load([item(1, "done"), item(2, "queued")]);
    dl.requestRemoval([1]);
    dl.requestRemoval([2]);
    await flush();
    expect(dl.removal).toBeNull();
    expect(sent()).toEqual([{ ids: [1], files: "keep" }, { ids: [2], files: "keep" }]);
  });

  it("Angefangenes fragt erst und tut bei „Abbrechen“ nichts", async () => {
    const { dl } = await load([started(1), item(2, "done")]);
    dl.requestRemoval([1, 2]);
    await flush();
    expect(dl.removalItems.map((i) => i.id)).toEqual([1, 2]);
    expect(dl.items).toHaveLength(2);
    dl.removal = null;
    dl.confirmRemoval();
    expect(sent()).toEqual([]);
    dl.requestRemoval([1, 2]);
    dl.confirmRemoval();
    await flush();
    expect(sent()).toEqual([{ ids: [1, 2], files: "keep" }]);
  });

  it("„Datei löschen“ fragt immer, Papierkorb ist die Vorgabe", async () => {
    const { dl } = await load([item(1, "done"), item(2, "done")]);
    dl.requestRemoval([1], { files: true });
    expect(dl.removal).not.toBeNull();
    expect(sent()).toEqual([]);
    dl.confirmRemoval();
    dl.requestRemoval([2], { files: true });
    dl.confirmRemoval(true);
    await flush();
    expect(sent()).toEqual([{ ids: [1], files: "trash" }, { ids: [2], files: "delete" }]);
  });

  it("Entf: die Auswahl rückt erst nach der Zusage weiter", async () => {
    const { dl } = await load([item(3, "done"), { ...started(2), position: 2 }, { ...item(1, "queued"), position: 1 }]);
    dl.selected = 2;
    dl.removeSelected();
    expect(dl.selected).toBe(2);
    dl.confirmRemoval();
    expect(dl.selected).toBe(3);
    dl.removeSelected();
    expect(dl.selected).toBe(1);
    dl.removeSelected();
    expect(dl.selected).toBeNull();
  });

  it("Laufendes fragt immer, auch wenn die Liste noch keinen Stand kennt", async () => {
    const { dl } = await load([item(1, "running")]);
    api.channel!.onmessage([{ id: 1, state: "running", done: 50, total: 100, speed: 1, connections: 1, segments: null, error: null }]);
    // In der Datenbank steht ohne Range bis zum Schluss 0
    await dl.reload();
    expect(dl.items[0].done).toBe(50);
    dl.requestRemoval([1]);
    expect(dl.removal).not.toBeNull();
    expect(sent()).toEqual([]);
    // Beim Anhalten zählt wieder die Datenbank
    rows = [{ ...item(1, "paused"), done: 40 }];
    await dl.reload();
    expect(dl.items[0].done).toBe(40);
  });

  it("unbekannte Einträge öffnen keine Rückfrage", async () => {
    const { dl } = await load([item(1, "done")]);
    dl.requestRemoval([9], { files: true });
    expect(dl.removal).toBeNull();
  });
});

describe("Liste leeren", () => {
  const sent = () => api.calls.filter((c) => c.cmd === "remove_items").map((c) => c.args);

  it("nur fertige: unfertige bleiben", async () => {
    const { dl } = await load([item(1, "running"), item(2, "done")]);
    const h = held();
    api.handlers.remove_items = () => h.p;
    void dl.clearList(false);
    void dl.clearList(false);
    expect(dl.items.map((i) => i.id)).toEqual([1]);
    await flush();
    expect(sent()).toEqual([{ ids: [2], files: "keep" }]);
    rows = [item(1, "running")];
    h.ok({ removed: [2], failed: [] });
    await flush();
    expect(dl.bulk).toBeNull();
  });

  it("bei einem Fehler erscheint wieder, was noch da ist", async () => {
    const { dl } = await load([item(1, "paused"), item(2, "done")]);
    api.handlers.remove_items = () => ((rows = [item(1, "paused")]), Promise.reject("kaputt"));
    await dl.clearList(true);
    expect(dl.items.map((i) => i.id)).toEqual([1]);
    expect(sent()).toEqual([{ ids: [1, 2], files: "keep" }]);
  });

  it("trifft nur, was angezeigt wurde, nicht was im Kern inzwischen dazukam", async () => {
    const { dl } = await load([item(1, "done")]);
    rows = [item(9, "queued"), item(1, "done")];
    await dl.clearList(true);
    expect(sent()).toEqual([{ ids: [1], files: "keep" }]);
    expect(count("clear_list")).toBe(0);
  });

  it("was sich nicht löschen ließ, bleibt und nennt den Grund", async () => {
    const { dl } = await load([item(1, "paused", "a.mkv"), item(2, "done")]);
    api.handlers.remove_items = () => ((rows = [item(1, "paused", "a.mkv")]), { removed: [2], failed: [{ id: 1, reason: "Teildatei gesperrt" }] });
    await dl.clearList(true);
    expect(dl.items.map((i) => i.id)).toEqual([1]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["Nicht entfernt: a.mkv. Teildatei gesperrt"]);
  });
});

describe("Alle pausieren", () => {
  it("sperrt die betroffenen Einträge sofort", async () => {
    const { dl } = await load([item(1, "running"), item(2, "done")]);
    const h = held();
    api.handlers.pause_all = () => h.p;
    void dl.pauseAll();
    void dl.pauseAll();
    expect({ ...dl.pending }).toEqual({ 1: "pause" });
    await flush();
    expect(count("pause_all")).toBe(1);
    h.ok();
    await flush();
    expect({ ...dl.pending }).toEqual({});
  });
});

describe("Aktionen für die ganze Liste bei Filter oder Suche", () => {
  it("treffen nur das Sichtbare", async () => {
    const { dl } = await load([item(1, "done", "Bild.png"), item(2, "done"), item(3, "queued", "Bild2.png"), item(4, "queued"), item(5, "paused", "Bild3.png"), item(6, "failed")]);
    expect(dl.scoped).toBe(false);
    dl.query = " bild ";
    expect(dl.scoped).toBe(true);
    await dl.pauseAll();
    await dl.resumeAll();
    await dl.clearList(false);
    const cmds = api.calls.filter((c) => /pause|resume|remove|clear/.test(c.cmd)).map((c) => [c.cmd, c.args]);
    expect(cmds).toEqual([["pause_items", { ids: [3] }], ["resume_items", { ids: [5] }], ["remove_items", { ids: [1], files: "keep" }]]);
  });

  it("nur Leerzeichen sind keine Suche", async () => {
    const { dl } = await load([item(1, "done")]);
    dl.query = "  ";
    expect(dl.scoped).toBe(false);
    dl.filter = "done";
    expect(dl.scoped).toBe(true);
  });
});

describe("Wenn das Backend hängt", () => {
  const texts = (dl: { toasts: { text: string }[] }) => dl.toasts.map((t) => t.text);

  it("Entfernen: nach 5 s ein Hinweis, er geht mit der Antwort", async () => {
    const { dl } = await load([item(1, "done")]);
    const h = held();
    api.handlers.remove_items = () => h.p;
    void dl.removeItems([1], "trash");
    await vi.advanceTimersByTimeAsync(4000);
    expect(texts(dl)).toEqual([]);
    await vi.advanceTimersByTimeAsync(30_000);
    expect(texts(dl)).toEqual(["Löschen dauert noch …"]);
    rows = [];
    h.ok({ removed: [1], failed: [] });
    await flush();
    expect(texts(dl)).toEqual([]);
  });

  it("Sammelaktion: eine zweite wird nicht still verworfen", async () => {
    const { dl } = await load([item(1, "running"), item(2, "paused"), item(3, "paused")]);
    const h = held();
    api.handlers.pause_all = () => h.p;
    void dl.pauseAll();
    await dl.resumeItems([2, 3]);
    await dl.clearList(true);
    expect(texts(dl)).toEqual(["Vorherige Aktion läuft noch"]);
    await vi.advanceTimersByTimeAsync(6000);
    expect(texts(dl)).toEqual(["Pausieren dauert noch …"]);
    h.ok();
    await flush();
    expect(texts(dl)).toEqual([]);
    expect(dl.bulk).toBeNull();
  });

  it("antwortet die Liste einmal nicht, geht es nach 10 s weiter", async () => {
    const { dl } = await load([item(1, "running"), item(2, "done")]);
    const list = api.handlers.list;
    api.handlers.list = () => new Promise(() => {});
    void dl.pause(1);
    await flush();
    rows = [item(1, "paused"), item(2, "done")];
    api.handlers.list = list;
    await vi.advanceTimersByTimeAsync(11_000);
    expect({ ...dl.pending }).toEqual({});
    expect(texts(dl)).toEqual(["Die Liste antwortet nicht"]);
    await dl.reload();
    expect(dl.items[0].state).toBe("paused");
  });
});

describe("Neu laden", () => {
  const sent = () => api.calls.filter((c) => c.cmd === "reload_items").map((c) => c.args);

  it("fragt nur, wenn Geladenes verloren geht", async () => {
    const { dl } = await load([item(1, "done"), item(2, "failed"), { ...item(3, "paused"), done: 5 }]);
    api.handlers.reload_items = () => 0;
    dl.requestReload([1, 2]);
    await flush();
    expect(sent()).toEqual([{ ids: [1, 2] }]);
    dl.requestReload([1, 3]);
    await flush();
    expect(sent()).toHaveLength(1);
    expect(dl.reloadAsk).toEqual([1, 3]);
    dl.confirmReload();
    await flush();
    expect(sent()[1]).toEqual({ ids: [1, 3] });
    expect(dl.reloadAsk).toBeNull();
  });

  it("doppelte Klicks lösen nur einen Befehl aus, danach ist alles wieder frei", async () => {
    const { dl } = await load([item(1, "done")]);
    const h = held();
    api.handlers.reload_items = () => h.p;
    void dl.reloadItems([1]);
    void dl.reloadItems([1]);
    expect(dl.reaction(1)).toBe("Wird gestartet …");
    await flush();
    expect(sent()).toHaveLength(1);
    rows = [item(1, "queued")];
    h.ok(0);
    await flush();
    expect(dl.pending[1]).toBeUndefined();
    expect(dl.items[0].state).toBe("queued");
  });

  it("sagt, wenn der Browser die Datei holt", async () => {
    const { dl } = await load([item(1, "done"), item(2, "done")]);
    api.handlers.reload_items = (a) => (a.ids as number[]).length;
    await dl.reloadItems([1]);
    await dl.reloadItems([1, 2]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["Datei kommt über deinen Browser", "2 Dateien kommen über deinen Browser"]);
  });

  it("nach einem Fehler bleibt der Eintrag, wie er war", async () => {
    const { dl } = await load([item(1, "done")]);
    api.handlers.reload_items = () => Promise.reject("VPN fehlt");
    await dl.reloadItems([1]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["VPN fehlt"]);
    expect([dl.pending[1], dl.items[0].state]).toEqual([undefined, "done"]);
  });
});

describe("Meldungen", () => {
  it("was das Backend selbst meldet, erscheint als Hinweis", async () => {
    const { dl } = await load([]);
    api.events["velo://notice"]({ payload: { kind: "error", text: "Nicht geladen: „a.zip“. Platte voll" } });
    expect(dl.toasts.map((t) => [t.kind, t.text])).toEqual([["error", "Nicht geladen: „a.zip“. Platte voll"]]);
  });

  it("schon geladene Dateien werden mit Speicherort gesammelt, jede nur einmal", async () => {
    const { dl } = await load([]);
    const file = (id: number) => ({ id, filename: `${id}.rar`, path: `C:\\Downloads\\${id}.rar` });
    for (const id of [1, 2, 1]) api.events["velo://already"]({ payload: file(id) });
    expect(dl.duplicates.map((d) => d.path)).toEqual([file(1).path, file(2).path]);
    api.handlers.redownload_items = () => null;
    await dl.redownload([2]);
    expect(api.calls.filter((c) => c.cmd === "redownload_items").map((c) => c.args)).toEqual([{ ids: [2] }]);
  });

  it("viele Übernahmen aus dem Browser ergeben eine Meldung", async () => {
    const { dl } = await load([]);
    for (let i = 0; i < 50; i++) api.events["velo://added"]({ payload: [`${i}.zip`, i % 2 ? "new" : "already"] });
    await flush();
    expect(dl.toasts.map((t) => t.text)).toEqual(["Vom Browser: 25 hinzugefügt, 25 schon vorhanden"]);
    expect(count("list")).toBeLessThan(6);
    await vi.advanceTimersByTimeAsync(5000);
    expect(dl.toasts).toHaveLength(0);
    api.events["velo://added"]({ payload: ["neu.zip", "new"] });
    expect(dl.toasts.map((t) => t.text)).toEqual(["Vom Browser übernommen: neu.zip"]);
  });

  it("ein einzelner schon vorhandener Link nennt den Namen", async () => {
    const { dl } = await load([item(1, "done", "film.mkv")]);
    api.handlers.grab_links = () => ({ links: [{ url: "https://x.test/1", kind: "direct", host: "x.test", name: null }], packages: [] });
    api.handlers.add_url = () => "already";
    await dl.addFromText("https://x.test/1");
    expect(dl.toasts.map((t) => t.text)).toEqual(["Schon geladen oder in der Liste: film.mkv"]);
  });

  it("auch ein einzelner neuer Link bekommt einen Hinweis", async () => {
    const { dl } = await load([]);
    api.handlers.grab_links = () => ({ links: [{ url: "https://x.test/7", kind: "direct", host: "x.test", name: null }], packages: [] });
    api.handlers.add_url = () => ((rows = [item(7, "queued", "neu.zip")]), "new");
    await dl.addFromText("https://x.test/7");
    expect(dl.toasts.map((t) => t.text)).toEqual(["Hinzugefügt: neu.zip"]);
  });

  it("„Fertig“ kommt auch, wenn die Liste den Stand schon kannte", async () => {
    const { dl } = await load([item(1, "done", "a.zip")]);
    const t: Tick = { id: 1, state: "done", done: 100, total: 100, speed: 0, connections: 0, segments: null, error: null };
    api.channel!.onmessage([t]);
    expect(dl.toasts.map((x) => x.text)).toEqual(["Fertig: a.zip"]);
    // Das Angebot kommt aus Rust, ein Fenster öffnet sich nie von selbst
    expect(dl.archiveOffers).toEqual([]);
  });
});

describe("Archive", () => {
  const job = (key: number, status: ArchiveJob["status"], x: Partial<ArchiveJob> = {}): ArchiveJob => ({
    key, id: 1, name: "a.part1.rar", status, percent: 0, error: null, folder: null, note: null, ...x,
  });
  const show = async (...jobs: ArchiveJob[]) => {
    api.events["velo://archives"]({ payload: jobs });
    await flush();
  };
  const parts = () => [item(1, "done", "a.part1.rar"), item(2, "done", "a.part2.rar"), item(3, "done", "b.zip")];
  const sent = (cmd: string) => api.calls.filter((c) => c.cmd === cmd).map((c) => c.args);

  it("holt die Aufträge beim Start und folgt danach den Meldungen", async () => {
    await load(parts());
    api.handlers.archive_jobs = () => [job(1, "offered")];
    const { dl } = await import("./downloads.svelte");
    await dl.init();
    expect(dl.archiveJobs.map((j) => j.status)).toEqual(["offered"]);
    await show(job(1, "running", { percent: 7 }), job(2, "waiting", { id: 3 }));
    expect(dl.archiveJobs.map((j) => [j.key, j.percent])).toEqual([[1, 7], [2, 0]]);
  });

  it("nach dem Aufräumen zeigt nichts mehr auf die entfernten Teile", async () => {
    const { dl } = await load(parts());
    await show(job(1, "cleaning"));
    dl.trimSelection();
    dl.click(dl.rows.find((r) => r.pack)!.id);
    expect(dl.markedPack?.parts.map((i) => i.id).sort()).toEqual([1, 2]);
    dl.menu = { x: 0, y: 0, ids: [1, 2], entries: [], order: [1, 2, 3] };
    dl.archiveOffers = [{ id: 1, filename: "a.part1.rar" }];
    rows = [parts()[2]];
    await show(job(1, "done", { folder: "C:/a.entpackt" }));
    expect([dl.items.map((i) => i.id), dl.rows.map((r) => r.id)]).toEqual([[3], [3]]);
    expect([dl.selected, dl.marked.size, dl.markedPack, dl.menu, dl.archiveOffers]).toEqual([null, 0, null, null, []]);
  });

  it("die Liste kommt auch neu, wenn das Aufräumen zu kurz war, um es zu sehen", async () => {
    const { dl } = await load(parts());
    await show(job(1, "running"));
    let before = count("list");
    await show(job(1, "running", { percent: 50 }));
    expect(count("list")).toBe(before);
    rows = [parts()[2]];
    await show(job(1, "done"));
    expect(dl.items.map((i) => i.id)).toEqual([3]);
    before = count("list");
    await show(job(1, "done"));
    expect(count("list")).toBe(before);
    // Scheitert das Aufräumen, kann trotzdem schon etwas weg sein
    await show(job(2, "cleaning"));
    before = count("list");
    await show(job(2, "problem"));
    expect(count("list")).toBeGreaterThan(before);
  });

  it("was schon entpackt wird, öffnet kein Fenster, auch nicht über Teil 2", async () => {
    const { dl } = await load(parts());
    for (const status of ["waiting", "running", "cleaning"] as const) {
      await show(job(1, status));
      dl.offerArchive(dl.items[1]);
      dl.offerArchive(dl.items[0], true);
      dl.openArchive([1, 2]);
    }
    expect(dl.archiveOffers).toEqual([]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["Wird schon entpackt: a.part1.rar"]);
    dl.offerArchive(dl.items[2]);
    expect(dl.archiveOffers.map((o) => o.id)).toEqual([3]);
  });

  it("wartet ein Auftrag auf den Nutzer, öffnet sich das Fenster", async () => {
    const { dl } = await load(parts());
    for (const status of ["offered", "password", "problem", "done"] as const) {
      await show(job(1, status));
      dl.openArchiveJob(dl.archiveJobs[0]);
      expect(dl.archiveOffers.map((o) => o.id)).toEqual([1]);
      dl.dismissArchive(1);
    }
    expect(dl.toasts).toEqual([]);
  });

  it("lädt Teil 1 gerade neu, sagt „Ansehen“ das, statt nichts zu tun", async () => {
    const { dl } = await load([item(1, "running", "a.part1.rar")]);
    await show(job(1, "problem"));
    dl.openArchiveJob(dl.archiveJobs[0]);
    expect(dl.archiveOffers).toEqual([]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["Das Archiv wird erst nach Abschluss des Downloads entpackt."]);
  });

  it("Befehle gehen mit der Nummer des Auftrags hinaus, Fehler werden gezeigt", async () => {
    const { dl } = await load(parts());
    await show(job(7, "running"), job(8, "offered", { id: 3 }));
    await dl.startArchives([8]);
    await dl.startArchives(null);
    expect(sent("start_archives")).toEqual([{ keys: [8] }, { keys: null }]);
    await dl.dismissArchives([7]);
    expect([sent("dismiss_archives"), dl.stopping]).toEqual([[{ keys: [7] }], [7]]);
    await show(job(7, "running", { percent: 9 }));
    expect(dl.stopping).toEqual([7]);
    // Kam der Abbruch zu spät, darf ein neuer Versuch nicht nach Abbrechen aussehen
    await show(job(7, "problem", { error: "x" }));
    expect(dl.stopping).toEqual([]);
    await show(job(7, "running"));
    api.handlers.dismiss_archives = () => Promise.reject("geht nicht");
    await dl.dismissArchives([7]);
    expect([dl.stopping, dl.toasts.map((t) => t.text)]).toEqual([[], ["geht nicht"]]);
  });

  it("lädt beschädigte Teile neu und öffnet danach nichts von selbst", async () => {
    const parts = [item(1, "done", "a.part1.rar"), item(2, "done", "a.part2.rar"), item(3, "paused", "a.part3.rar")];
    const { dl } = await load(parts);
    dl.offerArchive(dl.items[0], true);
    expect(dl.archiveOffers).toEqual([{ id: 1, filename: "a.part1.rar", test: true }]);
    dl.dismissArchive(1);
    await dl.reloadParts([
      { id: 2, name: "a.part2.rar", kind: "damaged", detail: null },
      { id: 3, name: "a.part3.rar", kind: "stopped", detail: null },
      { id: null, name: "a.part4.rar", kind: "missing", detail: null },
    ]);
    const sent = api.calls.filter((c) => c.cmd.endsWith("_items")).map((c) => [c.cmd, c.args.ids]);
    expect(sent).toEqual([["redownload_items", [2]], ["resume_items", [3]]]);

    rows = parts.map((p) => ({ ...p, state: "done" as const }));
    await dl.reload();
    api.channel!.onmessage([{ id: 2, state: "done", done: 100, total: 100, speed: 0, connections: 0, segments: null, error: null }]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["Fertig: a.part2.rar"]);
    expect(dl.archiveOffers).toEqual([]);
  });
});

describe("Ansicht der Liste", () => {
  const ids = (dl: { visible: Item[] }) => dl.visible.map((i) => i.id);

  it("zeigt die Warteschlange in Startreihenfolge und zählt die Plätze", async () => {
    const { dl } = await load([
      { ...item(4, "queued"), position: 1 }, { ...item(3, "running"), position: 3 },
      { ...item(2, "queued"), position: 2 }, { ...item(1, "done"), finished_at: 5 },
    ]);
    expect(ids(dl)).toEqual([3, 4, 2, 1]);
    expect([...dl.places]).toEqual([[4, 1], [2, 2]]);
    // Der Platz gilt für die ganze Liste, nicht nur für das Sichtbare
    dl.query = "/2";
    expect(ids(dl)).toEqual([2]);
    expect(dl.places.get(2)).toBe(2);
  });

  it("Termin abgelaufen: der Eintrag bekommt ohne neue Liste seinen Platz", async () => {
    const { dl } = await load([{ ...item(1, "queued"), scheduled_at: Date.now() / 1000 + 3 }]);
    expect(dl.places.size).toBe(0);
    await vi.advanceTimersByTimeAsync(5000);
    expect(dl.places.get(1)).toBe(1);
  });

  it("merkt sich die Sortierung", async () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });
    const list = [item(1, "queued", "b"), item(2, "queued", "a")];
    const first = await load(list);
    expect(ids(first.dl)).toEqual([1, 2]);
    first.dl.sortBy("name");
    expect(ids(first.dl)).toEqual([2, 1]);
    const second = await load(list);
    expect(second.dl.sort).toEqual({ key: "name", reverse: false });
    second.dl.sortBy("name");
    expect(ids(second.dl)).toEqual([1, 2]);
    vi.unstubAllGlobals();
  });

  it("gerade fertig: steht sofort oben bei den Fertigen", async () => {
    const { dl } = await load([{ ...item(1, "done"), finished_at: 5 }, item(2, "running")]);
    api.handlers.list = () => new Promise(() => {});
    api.channel!.onmessage([{ id: 2, state: "done", done: 100, total: 100, speed: 0, connections: 0, segments: null, error: null }]);
    expect(ids(dl)).toEqual([2, 1]);
  });

  it("geht auch, wenn der Speicher gesperrt ist", async () => {
    vi.stubGlobal("localStorage", { getItem: () => { throw new Error("gesperrt"); }, setItem: () => { throw new Error("voll"); } });
    const { dl } = await load([]);
    dl.sortBy("size");
    expect(dl.sort.key).toBe("size");
    vi.unstubAllGlobals();
  });
});

describe("Mehrfachauswahl", () => {
  const sent = (cmd: string) => api.calls.filter((c) => c.cmd === cmd).map((c) => c.args);
  const marked = (dl: { marked: Set<number> }) => [...dl.marked].sort();
  const key = (k: string, mods = {}) => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, ...mods });
  const list = () => [
    { ...item(1, "running"), position: 1 }, { ...item(2, "queued"), position: 2 },
    { ...item(3, "paused"), position: 3 }, { ...item(4, "failed"), position: 4 }, item(5, "done"),
  ];

  it("Klick, Strg, Umschalt und Strg+A", async () => {
    const { dl } = await load(list());
    dl.click(2);
    dl.click(2);
    expect([dl.selected, marked(dl), dl.multi]).toEqual([2, [2], false]);
    dl.click(4, { ctrlKey: true });
    expect([dl.selected, marked(dl), dl.multi]).toEqual([4, [2, 4], true]);
    dl.click(1, { shiftKey: true });
    expect([dl.selected, marked(dl)]).toEqual([1, [1, 2, 3, 4]]);
    expect(dl.selectByKey(key("a", { ctrlKey: true }))).toBe(true);
    expect([dl.selected, marked(dl)]).toEqual([1, [1, 2, 3, 4, 5]]);
    expect(dl.selectByKey(key("Enter"))).toBe(false);
    dl.selectByKey(key("Escape"));
    expect([dl.selected, marked(dl), dl.multi]).toEqual([null, [], false]);
  });

  it("Tasten und Klicks holen die Zeile ins Bild, Strg+A und Kürzen nicht", async () => {
    const { dl } = await load(list());
    dl.selectByKey(key("ArrowDown"));
    expect(dl.reveal?.id).toBe(1);
    const before = dl.reveal;
    dl.selectByKey(key("a", { ctrlKey: true }));
    dl.filter = "failed";
    dl.trimSelection();
    expect(dl.selected).toBe(4);
    expect(dl.reveal).toBe(before);
  });

  it("Strg+Klick zum Abwählen: der Fokus geht zur aktuellen Zeile, ohne zu rollen", async () => {
    const { dl } = await load(list());
    dl.click(1);
    dl.click(2, { ctrlKey: true });
    dl.click(4, { ctrlKey: true });
    expect(dl.reveal).toEqual({ id: 4 });
    dl.click(4, { ctrlKey: true });
    expect(dl.reveal).toEqual({ id: dl.selected, still: true });
    expect(marked(dl)).toEqual([1, 2]);
  });

  it("Aktionen treffen nur, was zu sehen ist", async () => {
    const { dl } = await load(list());
    dl.selectByKey(key("a", { ctrlKey: true }));
    dl.trimSelection();
    dl.query = "/2";
    // schon bevor die Auswahl gekürzt ist
    expect(dl.markedItems.map((i) => i.id)).toEqual([2]);
    dl.trimSelection();
    expect([dl.selected, marked(dl)]).toEqual([2, [2]]);
    // nach dem Leeren der Suche kommt nichts still zurück
    dl.query = "";
    dl.trimSelection();
    expect(marked(dl)).toEqual([2]);
  });

  it("ausgeblendeter einzelner Eintrag: Entf trifft ihn nicht", async () => {
    const { dl } = await load(list());
    dl.click(5);
    dl.filter = "failed";
    dl.removeSelected();
    await flush();
    expect(sent("remove_items")).toEqual([]);
  });

  it("verschwindet ein Eintrag aus der Liste, schrumpft die Auswahl", async () => {
    const { dl } = await load(list());
    dl.trimSelection();
    dl.click(2);
    dl.click(4, { shiftKey: true });
    rows = rows.filter((r) => r.id !== 4);
    await dl.reload();
    dl.trimSelection();
    expect([dl.selected, marked(dl)]).toEqual([3, [2, 3]]);
  });

  it("pausiert und setzt nur die passenden fort", async () => {
    const { dl } = await load(list());
    dl.selectByKey(key("a", { ctrlKey: true }));
    const h = held();
    api.handlers.pause_items = () => h.p;
    void dl.pauseMarked();
    void dl.pauseMarked();
    expect({ ...dl.pending }).toEqual({ 1: "pause", 2: "pause" });
    expect(dl.bulk).toBe("pause");
    await flush();
    expect(sent("pause_items")).toEqual([{ ids: [1, 2] }]);
    h.ok();
    await flush();
    expect({ ...dl.pending }).toEqual({});
    await dl.resumeMarked();
    expect(sent("resume_items")).toEqual([{ ids: [3, 4] }]);
    expect(count("pause_all") + count("resume_all")).toBe(0);
  });

  it("gibt es nichts zu tun, geht kein Befehl hinaus", async () => {
    const { dl } = await load([item(1, "done"), item(2, "done")]);
    dl.selectByKey(key("a", { ctrlKey: true }));
    await dl.pauseMarked();
    await dl.resumeMarked();
    await dl.togglePause();
    expect(count("pause_items") + count("resume_items")).toBe(0);
    expect(dl.bulk).toBeNull();
  });

  it("Leertaste: läuft oder wartet etwas, pausiert sie alle, sonst setzt sie fort", async () => {
    const { dl } = await load(list());
    dl.selectByKey(key("a", { ctrlKey: true }));
    await dl.togglePause();
    dl.click(3);
    dl.click(4, { ctrlKey: true });
    await dl.togglePause();
    expect(sent("pause_items")).toEqual([{ ids: [1, 2] }]);
    expect(sent("resume_items")).toEqual([{ ids: [3, 4] }]);
    // ein einzelner startet wie bisher sofort
    dl.click(3);
    await dl.togglePause();
    expect(sent("resume")).toEqual([{ id: 3 }]);
  });

  it("schlägt die Sammelaktion fehl, sind die Knöpfe wieder frei", async () => {
    const { dl } = await load(list());
    dl.selectByKey(key("a", { ctrlKey: true }));
    api.handlers.pause_items = () => Promise.reject("kaputt");
    await dl.pauseMarked();
    expect([dl.bulk, { ...dl.pending }]).toEqual([null, {}]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["kaputt"]);
  });

  it("Entf entfernt alle markierten, danach ist der nächste ausgewählt", async () => {
    const { dl } = await load(list());
    dl.click(2);
    dl.click(4, { shiftKey: true });
    dl.removeSelected();
    expect([dl.selected, marked(dl)]).toEqual([5, [5]]);
    await flush();
    expect(sent("remove_items")).toEqual([{ ids: [2, 3, 4], files: "keep" }]);
    dl.click(1);
    dl.click(5, { ctrlKey: true });
    dl.removeSelected(true);
    expect(dl.removal?.ids).toEqual([1, 5]);
  });

  it("das X einer Zeile entfernt nur diese", async () => {
    const { dl } = await load(list());
    dl.click(2);
    dl.click(4, { shiftKey: true });
    dl.requestRemoval([3]);
    expect([dl.selected, marked(dl)]).toEqual([4, [2, 4]]);
  });

  it("ganzes Archiv: nur die Teile im selben Ordner", async () => {
    const part = (id: number, path: string) => ({ ...item(id, "queued"), path, filename: path.slice(5) });
    const { dl } = await load([part(1, "D:/A/x.part1.rar"), part(2, "D:/A/x.part2.rar"), part(3, "D:/B/x.part1.rar"), part(4, "D:/A/y.part1.rar")]);
    // Erst die flache Liste
    dl.toggleGrouping();
    dl.click(2);
    dl.selectArchive(dl.selectedItem!);
    expect([dl.selected, marked(dl)]).toEqual([2, [1, 2]]);
    // Zusammengefasst (Standard) ist das Paket die aktuelle Zeile
    dl.toggleGrouping();
    dl.selectArchive(dl.items[1]);
    expect([dl.selected, marked(dl)]).toEqual([-1, [1, 2]]);
  });
});

describe("Reihenfolge ändern", () => {
  const ids = (dl: { visible: Item[] }) => dl.visible.map((i) => i.id);
  const sent = () => api.calls.filter((c) => c.cmd === "reorder").map((c) => c.args);
  const list = (n = 4) => Array.from({ length: n }, (_, i) => ({ ...item(i + 1, "queued"), position: i + 1 }));
  /** Kern: verschiebt wirklich */
  const core = async (args: Args) => {
    const order = applyMove(queueOrder(rows), args.ids as number[], args.before as number | null);
    rows = rows.map((r) => ({ ...r, position: order.indexOf(r.id) + 1 }));
  };

  it("verschiebt sofort und schickt „vor Eintrag X“", async () => {
    const { dl } = await load(list());
    api.handlers.reorder = core;
    void dl.move([3], "up");
    expect(ids(dl)).toEqual([1, 3, 2, 4]);
    expect(dl.places.get(3)).toBe(2);
    await flush();
    expect(sent()).toEqual([{ ids: [3], before: 2 }]);
    await dl.move([3, 4], "top");
    expect(ids(dl)).toEqual([3, 4, 1, 2]);
    await dl.move([3], "bottom");
    expect(sent().at(-1)).toEqual({ ids: [3], before: null });
    expect(rows.map((r) => r.position)).toEqual([2, 3, 4, 1]);
  });

  it("schnelle Tasten: jede zählt, nie zwei Befehle gleichzeitig", async () => {
    const { dl } = await load(list(6));
    const h = held();
    api.handlers.reorder = (a) => (sent().length === 1 ? h.p.then(() => core(a)) : core(a));
    void dl.move([6], "up");
    await flush();
    void dl.move([6], "up");
    void dl.move([6], "up");
    void dl.move([6], "up");
    expect(ids(dl)).toEqual([1, 6, 2, 3, 4, 5]);
    // eine Liste von vorher wirft nichts zurück
    await dl.reload();
    expect(ids(dl)).toEqual([1, 6, 2, 3, 4, 5]);
    expect(sent()).toHaveLength(1);
    h.ok();
    await flush();
    expect(sent()).toEqual([{ ids: [6], before: 5 }, { ids: [6], before: 2 }]);
    expect(ids(dl)).toEqual([1, 6, 2, 3, 4, 5]);
  });

  it("eine Liste, die vor dem Umordnen begann, kommt erst danach an", async () => {
    const { dl } = await load(list());
    api.handlers.reorder = core;
    const old = rows.map((r) => ({ ...r }));
    const h = held();
    const now = api.handlers.list;
    api.handlers.list = () => h.p;
    const first = dl.reload();
    void dl.move([4], "top");
    await flush();
    expect(sent()).toHaveLength(1);
    // Was danach noch abgefragt wird, bleibt offen: nur die alte Liste zählt
    api.handlers.list = () => new Promise(() => {});
    h.ok(old);
    await flush();
    expect(ids(dl)).toEqual([4, 1, 2, 3]);
    api.handlers.list = now;
    await vi.advanceTimersByTimeAsync(11_000);
    await first.catch(() => {});
    expect(ids(dl)).toEqual([4, 1, 2, 3]);
  });

  it("scheitert es, gilt wieder die echte Reihenfolge", async () => {
    const { dl } = await load(list());
    api.handlers.reorder = () => Promise.reject("gesperrt");
    await dl.move([4], "top");
    expect(ids(dl)).toEqual([1, 2, 3, 4]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["gesperrt"]);
  });

  it("Ziehen: alle markierten wandern zusammen, solange ordnet sich nichts um", async () => {
    const { dl } = await load([item(9, "running"), ...list(5)]);
    api.handlers.reorder = core;
    dl.click(2);
    dl.click(4, { ctrlKey: true });
    expect(dl.startDrag(4)).toBe(true);
    expect([...dl.drag!.ids].sort()).toEqual([2, 4]);
    // 1 startet von selbst: Die Zeile bleibt, bis losgelassen wird
    rows = rows.map((r) => (r.id === 1 ? { ...r, state: "running" as const } : r));
    await dl.reload();
    expect(ids(dl)).toEqual([9, 1, 2, 3, 4, 5]);
    await dl.endDrag(6);
    expect(sent()).toEqual([{ ids: [2, 4], before: null }]);
    expect(dl.drag).toBeNull();
    expect(ids(dl).slice(2)).toEqual([3, 5, 2, 4]);
    expect([...dl.marked].sort()).toEqual([2, 4]);
  });

  it("Ziehen: eine nicht markierte Zeile kommt allein, Esc ändert nichts", async () => {
    const { dl } = await load(list());
    dl.click(1);
    expect(dl.startDrag(3)).toBe(true);
    expect([...dl.marked]).toEqual([3]);
    await dl.endDrag();
    expect(dl.drag).toBeNull();
    expect(sent()).toEqual([]);
    expect(ids(dl)).toEqual([1, 2, 3, 4]);
  });

  it("Ziehen: geht nur in der Warteschlange, sonst steht da, warum", async () => {
    const { dl } = await load([item(9, "running"), item(8, "done"), ...list()]);
    for (const id of [9, 8]) expect(dl.startDrag(id)).toBe(false);
    expect(dl.toasts).toHaveLength(0);
    dl.filter = "queued";
    expect(dl.startDrag(1)).toBe(true);
    await dl.endDrag();
    dl.query = "bin";
    expect(dl.startDrag(1)).toBe(false);
    expect(dl.toasts).toHaveLength(1);
    expect(dl.toasts[0].text).toContain("Suche");
    expect(dl.drag).toBeNull();
  });

  it("Ziehen bei anderer Sortierung schaltet auf die Warteschlange um", async () => {
    const { dl } = await load(list());
    dl.sort = { key: "name", reverse: true };
    expect(dl.startDrag(1)).toBe(true);
    expect(dl.sort).toEqual({ key: "queue", reverse: false });
    expect(dl.drag?.order).toEqual([1, 2, 3, 4]);
    expect(dl.toasts).toHaveLength(1);
    expect(dl.toasts[0].text).toContain("Warteschlange");
    await dl.endDrag();
  });

  it("Laufendes und Fertiges bleibt, wo es ist", async () => {
    const { dl } = await load([item(1, "running"), item(2, "done"), ...list(4).slice(2)]);
    await dl.move([1, 2], "bottom");
    expect(sent()).toEqual([]);
  });

  it("bei anderer Sortierung schaltet Verschieben auf die Warteschlange um", async () => {
    const { dl } = await load(list());
    api.handlers.reorder = core;
    dl.sort = { key: "name", reverse: true };
    await dl.move([4], "top");
    await dl.move([3], "top");
    expect(dl.sort).toEqual({ key: "queue", reverse: false });
    expect(ids(dl)).toEqual([3, 4, 1, 2]);
    expect(dl.toasts).toHaveLength(1);
    expect(dl.toasts[0].text).toContain("Warteschlange");
  });

  it("bleibt nichts zu verschieben, bleibt auch die Sortierung", async () => {
    const { dl } = await load([item(1, "running"), item(2, "done")]);
    dl.sort = { key: "name", reverse: false };
    await dl.move([1, 2], "top");
    expect(dl.startDrag(1)).toBe(false);
    expect(dl.sort.key).toBe("name");
    expect(dl.toasts).toHaveLength(0);
  });
});

describe("Kontextmenü", () => {
  const list = () => [
    { ...item(1, "running"), position: 1, done: 10 }, { ...item(2, "queued"), position: 2 },
    { ...item(3, "queued"), position: 3 }, item(4, "done"),
  ];
  const actions = (dl: { menu: null | { entries: { id: string }[][] } }) => dl.menu?.entries.flat().map((e) => e.id);

  it("wählt die Zeile, eine bestehende Auswahl bleibt", async () => {
    const { dl } = await load(list());
    dl.openMenu({ x: 1, y: 2 }, 2);
    expect([[...dl.marked], dl.menu?.ids]).toEqual([[2], [2]]);
    expect(actions(dl)).toEqual(["folder", "start", "pause", "reload", "relocate", "rename", "down", "bottom", "copy", "remove"]);
    dl.menu = null;
    dl.click(3, { shiftKey: true });
    dl.openMenu({ x: 1, y: 2 }, 2);
    expect([dl.selected, dl.menu!.ids]).toEqual([3, [2, 3]]);
    dl.menu = null;
    dl.openMenu({ x: 1, y: 2 }, 4);
    expect([...dl.marked]).toEqual([4]);
  });

  it("bietet nichts an, was gerade schon läuft", async () => {
    const { dl } = await load(list());
    const h = held();
    api.handlers.pause = () => h.p;
    void dl.pause(1);
    dl.openMenu({ x: 1, y: 2 }, 1);
    expect(actions(dl)).not.toContain("pause");
    dl.menu = null;
    await dl.startNow(2);
    expect(dl.starting[2]).toBe(true);
    dl.openMenu({ x: 1, y: 2 }, 2);
    expect(actions(dl)).not.toContain("start");
    expect(actions(dl)).toContain("pause");
  });

  it("rollt die Liste nicht, sonst schlösse es sich gleich wieder", async () => {
    const { dl } = await load(list());
    dl.openMenu({ x: 1, y: 2 }, 2);
    expect(dl.reveal).toBeNull();
  });

  it("solange es offen ist, ordnet sich die Liste nicht um", async () => {
    const { dl } = await load(list());
    dl.filter = "active";
    dl.openMenu({ x: 1, y: 2 }, 1);
    rows = [{ ...item(1, "done") }, { ...item(2, "running") }, item(4, "done")];
    await dl.reload();
    expect(dl.visible.map((i) => [i.id, i.state])).toEqual([[1, "done"]]);
    expect(dl.menu).not.toBeNull();
    dl.menu = null;
    expect(dl.visible.map((i) => i.id)).toEqual([2]);
  });

  it("verschwindet ein Eintrag, schließt es", async () => {
    const { dl } = await load(list());
    dl.openMenu({ x: 1, y: 2 }, 4);
    rows = rows.filter((r) => r.id !== 3);
    await dl.reload();
    expect(dl.menu).not.toBeNull();
    rows = rows.filter((r) => r.id !== 4);
    await dl.reload();
    expect(dl.menu).toBeNull();
  });

  it("auf leerer Fläche bleibt die Auswahl", async () => {
    const { dl } = await load(list());
    dl.click(2);
    dl.openMenu({ x: 1, y: 2 }, null);
    expect(actions(dl)).toEqual(["all", "downloads"]);
    expect([...dl.marked]).toEqual([2]);
    dl.menu = null;
    dl.selectAll();
    expect(dl.marked.size).toBe(4);
  });

  it("Pausieren trifft auch Teile, die auf einen frischen Link warten", async () => {
    const waits = { ...item(5, "paused"), error: "Der Link ist abgelaufen. Velo wartet auf einen frischen aus dem Browser." };
    const { dl } = await load([...list(), waits, item(6, "paused")]);
    await dl.pauseItems([2, 5, 6]);
    await dl.pauseItems([5]);
    const cmds = api.calls.filter((c) => /^pause/.test(c.cmd)).map((c) => [c.cmd, c.args]);
    expect(cmds).toEqual([["pause_items", { ids: [2, 5] }], ["pause", { id: 5 }]]);
  });

  it("Pausieren und Fortsetzen treffen die Einträge des Menüs", async () => {
    const { dl } = await load(list());
    await dl.pauseItems([2, 3, 4]);
    await dl.pauseItems([1]);
    await dl.pauseItems([4]);
    await dl.resumeItems([4]);
    const cmds = api.calls.filter((c) => /^(pause|resume)/.test(c.cmd)).map((c) => [c.cmd, c.args]);
    expect(cmds).toEqual([["pause_items", { ids: [2, 3] }], ["pause", { id: 1 }]]);
  });
});

describe("Enter, Link kopieren, Ordner öffnen", () => {
  const cmds = () => api.calls.filter((c) => /^(open|resume|pause|show)/.test(c.cmd)).map((c) => [c.cmd, c.args]);

  it("Enter öffnet Fertiges und setzt Angehaltenes fort, sonst nichts", async () => {
    const { dl } = await load([item(1, "done"), item(2, "paused"), item(3, "failed"), item(4, "running"), item(5, "queued")]);
    for (const id of [1, 2, 3, 4, 5]) {
      dl.selected = id;
      await dl.activate();
    }
    expect(cmds()).toEqual([["open_file", { id: 1 }], ["resume", { id: 2 }], ["resume", { id: 3 }]]);
  });

  it("Enter bei mehreren öffnet keine Dateien", async () => {
    const { dl } = await load([item(1, "done"), item(2, "paused")]);
    dl.selectAll();
    await dl.activate();
    expect(cmds()).toEqual([["resume_items", { ids: [2] }]]);
  });

  it("kopiert die Adressen in der sichtbaren Reihenfolge", async () => {
    const writeText = vi.fn(async (_: string) => {});
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const { dl } = await load([{ ...item(1, "queued"), position: 2 }, { ...item(2, "queued"), position: 1 }]);
    await dl.copyLinks([1, 2]);
    await dl.copyLinks([1]);
    await dl.copyLinks([]);
    expect(writeText.mock.calls.map(([t]) => t)).toEqual(["https://x.test/2\nhttps://x.test/1", "https://x.test/1"]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["2 Links kopiert", "Link kopiert"]);
    vi.unstubAllGlobals();
  });

  it("kopiert auch, was bei offenem Menü aus dem Filter gefallen ist", async () => {
    const writeText = vi.fn(async (_: string) => {});
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    const { dl } = await load([item(1, "running"), item(2, "running")]);
    dl.filter = "active";
    dl.openMenu({ x: 1, y: 2 }, 1);
    rows = [item(1, "done"), item(2, "running")];
    await dl.reload();
    const { ids } = dl.menu!;
    dl.menu = null;
    await dl.copyLinks(ids);
    expect(writeText).toHaveBeenCalledWith("https://x.test/1");
    vi.unstubAllGlobals();
  });

  it("öffnet den Download-Ordner, ein Fehler wird gemeldet", async () => {
    const { dl } = await load([]);
    api.handlers.open_folder = () => Promise.reject("Ordner fehlt");
    await dl.openFolder();
    expect(cmds()).toEqual([["open_folder", { dir: null }]]);
    expect(dl.toasts.map((t) => t.text)).toEqual(["Ordner fehlt"]);
  });
});

describe("Einstellungen", () => {
  it("schnelle Änderungen: der zuletzt gesetzte Stand wird als letzter geschrieben", async () => {
    const { dl } = await load([]);
    const first = held();
    const sent: Settings[] = [];
    api.handlers.set_settings = (a) => {
      sent.push({ ...(a.settings as Settings) });
      return sent.length === 1 ? first.p : { interface: null, ip: null, blocked: false };
    };
    void dl.saveSettings({ max_parallel: 5 });
    void dl.saveSettings({ connections: 16 });
    const last = dl.saveSettings({ max_parallel: 9 });
    await flush();
    expect(sent).toHaveLength(1);
    first.ok({ interface: null, ip: null, blocked: false });
    await last;
    expect(sent).toHaveLength(2);
    expect(sent[1]).toMatchObject({ max_parallel: 9, connections: 16 });
    expect(dl.settings).toMatchObject({ max_parallel: 9, connections: 16 });
  });

  it("schlägt das Speichern fehl, zeigt die Oberfläche wieder den echten Stand", async () => {
    const { dl } = await load([]);
    api.handlers.set_settings = () => Promise.reject("Platte voll");
    await dl.saveSettings({ max_parallel: 9 });
    expect(dl.settings?.max_parallel).toBe(4);
  });
});

describe("Tempolimit", () => {
  it("steht in den Einstellungen und überlebt so den Neustart", async () => {
    const { dl } = await load([]);
    expect(dl.limit).toBe(0);
    await dl.setLimit(3 << 20);
    expect(dl.limit).toBe(3 << 20);
    const args = api.calls.filter((c) => c.cmd === "set_settings").map((c) => c.args);
    expect(args).toEqual([{ settings: { ...settings, limit_bps: 3 << 20 } }]);
  });

  it("gilt nach dem Start, wie es gespeichert ist", async () => {
    const { dl } = await load([]);
    api.handlers.get_settings = () => ({ ...settings, limit_bps: 5 << 20 });
    await dl.init();
    expect(dl.limit).toBe(5 << 20);
  });
});

describe("LinkGrabber", () => {
  const link = (n: string) => ({ url: `https://x.test/${n}`, kind: "direct" as const, host: "x.test", name: n });
  const checked = (a: Record<string, unknown>, x: object = {}) => ({
    url: a.url, kind: "direct", status: "online", size: 10, filename: String(a.url).split("/").pop(), content_type: null, resumable: true, message: null, ...x,
  });
  const show = (grabber: Awaited<ReturnType<typeof load>>["grabber"], names: string[]) =>
    grabber.show(names.map(link), [{ name: "P", members: names.map((_, i) => i) }]);
  const added = () => api.calls.filter((c) => c.cmd === "add_url").map((c) => c.args);

  it("auch Gescheitertes lässt sich wählen, vorausgewählt ist es nicht", async () => {
    const { grabber } = await load([]);
    const status: Record<string, string> = { a: "online", b: "offline", c: "limited", d: "unsupported" };
    api.handlers.check_link = (a) => checked(a, { status: status[String(a.url).slice(-1)] });
    api.handlers.add_url = () => "new";
    show(grabber, ["a", "b", "c", "d"]);
    await flush();
    expect(grabber.rows.map((r) => [r.selected, grabber.failed(r)])).toEqual([[true, false], [false, true], [false, true], [false, true]]);
    expect(grabber.failedRows).toHaveLength(3);
    for (const r of grabber.failedRows) grabber.select(r, true);
    expect((await grabber.addSelected(null)).new).toBe(4);
  });

  it("prüft einzelne und alle Gescheiterten noch einmal, jeden nur einmal zugleich", async () => {
    const { grabber } = await load([]);
    api.handlers.check_link = (a) => checked(a, { status: String(a.url).endsWith("a") ? "online" : "offline" });
    show(grabber, ["a", "b", "c"]);
    await flush();
    const h = held();
    api.handlers.check_link = (a) => h.p.then(() => checked(a));
    api.calls.length = 0;
    grabber.recheck([grabber.rows[1]]);
    grabber.recheck([grabber.rows[1]]);
    grabber.recheck(grabber.failedRows);
    await flush();
    expect(api.calls.filter((c) => c.cmd === "check_link").map((c) => c.args.url)).toEqual(["https://x.test/b", "https://x.test/c"]);
    expect(grabber.checking).toBe(2);
    h.ok();
    await flush();
    expect(grabber.rows.map((r) => [r.check?.status, r.selected])).toEqual([["online", true], ["online", true], ["online", true]]);
    expect(grabber.failedRows).toEqual([]);
  });

  it("kommt währenddessen eine Sammlung dazu, geht keine Prüfung verloren", async () => {
    const { grabber } = await load([]);
    api.handlers.check_link = (a) => checked(a, { status: "offline" });
    show(grabber, ["a"]);
    await flush();
    const h = held();
    api.handlers.check_link = () => h.p;
    grabber.recheck(grabber.failedRows);
    api.handlers.check_link = (a) => checked(a);
    show(grabber, ["b"]);
    h.ok(null);
    await flush();
    expect(grabber.rows.map((r) => r.check?.status)).toEqual(["online", "online"]);
  });

  it("Vorhandenes: gleiche Größe überspringen, sonst automatisch, je Eintrag und für alle wählbar", async () => {
    const { grabber } = await load([]);
    const there: Record<string, number | null> = { a: 10, b: 99, c: null, d: 10 };
    api.handlers.check_link = (a) => checked(a);
    api.handlers.existing_targets = (a) => (a.targets as { filename: string }[]).map((t) => there[t.filename]);
    api.handlers.add_url = () => "new";
    show(grabber, ["a", "b", "c", "d"]);
    await flush();
    expect(api.calls.filter((c) => c.cmd === "existing_targets").at(-1)?.args).toEqual({
      targets: ["a", "b", "c", "d"].map((filename) => ({ folder: "P", filename })),
    });
    expect(grabber.rows.map((r) => grabber.choice(r))).toEqual(["skip", "auto", null, "skip"]);
    expect(grabber.conflicts).toBe(3);
    grabber.existing = "rename";
    expect(grabber.rows.map((r) => grabber.choice(r))).toEqual(["rename", "rename", null, "rename"]);
    grabber.rows[0].existing = "replace";
    grabber.rows[3].existing = "skip";
    expect(await grabber.addSelected(null)).toEqual({ new: 3, resumed: 0, already: 1, browser: 0, errors: [] });
    expect(added().map((a) => [String(a.url).slice(-1), a.existing, a.filename])).toEqual([
      ["a", "replace", "a"], ["b", "rename", null], ["c", null, null],
    ]);
  });

  it("„Automatisch“ lädt nichts doppelt: Ob fortgesetzt, erkannt oder umbenannt wird, weiß nur der Kern", async () => {
    const { grabber } = await load([]);
    // a: am Ziel liegt eine andere Datei, b: Server nennt keine Größe
    api.handlers.check_link = (a) => checked(a, { size: String(a.url).endsWith("a") ? 10 : null });
    api.handlers.existing_targets = () => [99, 10];
    api.handlers.add_url = (a) => (String(a.url).endsWith("a") ? "resumed" : "already");
    show(grabber, ["a", "b"]);
    await flush();
    expect(await grabber.addSelected(null)).toEqual({ new: 0, resumed: 1, already: 1, browser: 0, errors: [] });
    expect(added().map((a) => a.existing)).toEqual([null, null]);
    grabber.rows[0].existing = "rename";
    await grabber.addSelected(null);
    expect(added().slice(2).map((a) => a.existing)).toEqual(["rename", null]);
  });

  it("gleicher Name, beide „Ersetzen“: Nur der erste ersetzt, der andere bekommt einen eigenen Namen", async () => {
    const { grabber } = await load([]);
    api.handlers.check_link = (a) => checked(a, { filename: String(a.url).endsWith("2") ? "Datei.zip" : "datei.zip" });
    api.handlers.existing_targets = (a) => (a.targets as unknown[]).map(() => 99);
    api.handlers.add_url = () => "new";
    show(grabber, ["0", "1", "2"]);
    grabber.show([link("3")], [{ name: "Q", members: [0] }]);
    await flush();
    grabber.setExisting("replace");
    grabber.rows[0].existing = "skip";
    expect(await grabber.addSelected(null)).toEqual({ new: 3, resumed: 0, already: 1, browser: 0, errors: [] });
    expect(added().map((a) => [a.folder, a.filename, a.existing])).toEqual([
      ["P", "datei.zip", "replace"], ["P", null, null], [null, "datei.zip", "replace"],
    ]);
  });

  it("neue Vorgabe für alle gilt auch für einzeln Gewähltes", async () => {
    const { grabber } = await load([]);
    api.handlers.check_link = (a) => checked(a);
    api.handlers.existing_targets = (a) => (a.targets as unknown[]).map(() => 10);
    show(grabber, ["a", "b"]);
    await flush();
    grabber.rows[0].existing = "replace";
    grabber.setExisting("skip");
    expect(grabber.rows.map((r) => grabber.choice(r))).toEqual(["skip", "skip"]);
  });

  it("Umbenennen und Paketordner ändern das Ziel", async () => {
    const { grabber } = await load([]);
    api.handlers.check_link = (a) => checked(a);
    api.handlers.existing_targets = (a) => (a.targets as { folder: string | null; filename: string }[]).map((t) => (!t.folder && t.filename === "neu" ? 10 : null));
    show(grabber, ["a", "b"]);
    await flush();
    expect(grabber.conflicts).toBe(0);
    grabber.rename(grabber.rows[0], "neu");
    grabber.setFolderPerPackage(false);
    await flush();
    expect(grabber.rows.map((r) => r.exists)).toEqual([10, null]);
    grabber.rename(grabber.rows[0], "a");
    await flush();
    expect(grabber.rows.map((r) => [r.rename, r.exists])).toEqual([[null, null], [null, null]]);
  });

  it("zählt die Ergebnisse", async () => {
    const { grabber } = await load([]);
    const how: Record<string, Added | null> = { a: "new", b: "resumed", c: "already", d: null };
    api.handlers.check_link = (a) => ({ url: a.url, kind: "direct", status: "online", size: 1, filename: null, content_type: null, resumable: true, message: null });
    api.handlers.add_url = (a) => {
      const k = String(a.url).slice(-1);
      return k === "e" ? Promise.reject("weg") : how[k];
    };
    grabber.show(["a", "b", "c", "d", "e"].map(link), [{ name: "P", members: [0, 1, 2, 3, 4] }]);
    await flush();
    expect(await grabber.addSelected(null)).toEqual({ new: 1, resumed: 1, already: 1, browser: 1, errors: ["https://x.test/e: weg"] });
  });

  it("eine zweite Sammlung kommt dazu und behält ihre eigenen Header", async () => {
    const { grabber } = await load([]);
    api.handlers.check_link = () => new Promise(() => {});
    grabber.show([link("a")], [{ name: "P", members: [0] }], [["Referer", "1"]]);
    grabber.show([link("a"), link("b")], [{ name: "P", members: [0, 1] }], [["Referer", "2"]]);
    expect(grabber.pkgs.flatMap((p) => p.rows).map((r) => [r.link.name, r.headers])).toEqual([
      ["a", [["Referer", "1"]]],
      ["b", [["Referer", "2"]]],
    ]);
  });

  it("die Prüfung überschreibt keine Auswahl von Hand", async () => {
    const { grabber } = await load([]);
    const h = held();
    api.handlers.check_link = () => h.p;
    grabber.show([link("a")], [{ name: "P", members: [0] }]);
    grabber.select(grabber.pkgs[0].rows[0], false);
    h.ok({ url: "https://x.test/a", kind: "direct", status: "online", size: 1, filename: null, content_type: null, resumable: true, message: null });
    await flush();
    expect(grabber.pkgs[0].rows[0].selected).toBe(false);
  });
});

describe("Dateien", () => {
  const CHECK = 11_000;

  it("verschiebt mehrere, zeigt den Stand und führt danach zum Ordner", async () => {
    const { dl } = await load([item(1, "done"), item(2, "paused")]);
    const h = held();
    api.handlers.choose_folder = () => "D:\\Filme";
    api.handlers.move_items = () => h.p;
    const done = dl.files.askMove([1, 2]);
    await flush();
    expect(api.calls.filter((c) => c.cmd === "move_items").map((c) => c.args)).toEqual([{ ids: [1, 2], dir: "D:\\Filme" }]);
    api.events["velo://moves"]({ payload: [{ id: 1, done: 45, total: 100, active: true }, { id: 2, done: 0, total: 0, active: false }] });
    expect([1, 2].map((id) => dl.reaction(id))).toEqual(["Wird verschoben … 45 %", "Wartet aufs Verschieben"]);
    dl.openMenu({ x: 0, y: 0 }, 1);
    expect(dl.menu?.entries.flat().map((e) => e.id)).toContain("stopmove");
    await dl.files.cancel([2]);
    expect(api.calls.at(-1)).toEqual({ cmd: "cancel_move", args: { ids: [2] } });
    api.events["velo://moves"]({ payload: [] });
    h.ok([{ id: 1, path: "D:/Filme/1.bin", error: null }, { id: 2, path: "C:/2.bin", error: "Abgebrochen" }]);
    await done;
    expect(dl.reaction(1)).toBeNull();
    const toast = dl.toasts.at(-1)!;
    expect(toast.text).toBe("1 Datei verschoben");
    toast.action!.run();
    expect(api.calls.at(-1)).toEqual({ cmd: "show_in_folder", args: { id: 1 } });
  });

  it("ohne gewählten Ordner passiert nichts", async () => {
    const { dl } = await load([item(1, "done")]);
    api.handlers.choose_folder = () => null;
    await dl.files.askMove([1]);
    expect(count("move_items")).toBe(0);
  });

  it("Umbenennen liefert den Grund, wenn es nicht geht", async () => {
    const { dl } = await load([item(1, "done")]);
    dl.files.askRename(1);
    expect(dl.files.renaming).toBe(1);
    api.handlers.rename_item = () => Promise.reject("„b.bin“ liegt dort schon.");
    expect(await dl.files.rename(1, "b.bin")).toBe("„b.bin“ liegt dort schon.");
    api.handlers.rename_item = () => "C:/c.bin";
    expect(await dl.files.rename(1, "c.bin")).toBeNull();
  });

  it("verschwundene Datei: Enter lädt sie neu, danach gilt sie wieder als da", async () => {
    const { dl } = await load([item(1, "done")]);
    api.handlers.missing_files = () => [1];
    await dl.files.check(Date.now() + CHECK);
    expect(dl.files.isMissing(dl.items[0])).toBe(true);
    // Nicht bei jedem Wechsel zum Fenster
    const asked = count("missing_files");
    await dl.files.check(Date.now() + CHECK + 1000);
    expect(count("missing_files")).toBe(asked);
    dl.selected = 1;
    await dl.activate();
    await flush();
    expect(count("open_file")).toBe(0);
    expect(count("reload_items")).toBe(1);
    api.channel!.onmessage([{ id: 1, state: "done", done: 100, total: 100, speed: 0, connections: 0, segments: null, error: null }]);
    expect(dl.files.isMissing(dl.items[0])).toBe(false);
  });

  it("LinkGrabber: anderer Ordner nur für diese Sammlung, mit Platzanzeige", async () => {
    const { grabber } = await load([]);
    api.handlers.disk_space = (a) => ({ dir: a.dir ?? "C:/D", drive: "D:", free: a.dir ? 30 : 1000 });
    api.handlers.check_link = (a) => ({ url: a.url, kind: "direct", status: "online", size: 50, filename: "a.bin", content_type: null, resumable: true, message: null });
    api.handlers.choose_folder = () => "D:/Filme";
    api.handlers.add_url = () => "new";
    const one = (n: number) => [{ url: `https://x.test/${n}`, kind: "direct" as const, host: "x.test", name: "a.bin" }];
    grabber.show(one(1), [{ name: "P", members: [0] }]);
    await flush();
    expect([grabber.space?.free, grabber.lacking]).toEqual([1000, 0]);
    await grabber.chooseDir();
    expect([grabber.dir, grabber.lacking]).toEqual(["D:/Filme", 20]);
    await grabber.addSelected(null);
    expect(api.calls.filter((c) => c.cmd === "existing_targets").at(-1)?.args.dir).toBe("D:/Filme");
    expect(api.calls.find((c) => c.cmd === "add_url")?.args.dir).toBe("D:/Filme");
    grabber.close();
    grabber.show(one(2), [{ name: "P", members: [0] }]);
    expect(grabber.dir).toBeNull();
    await flush();
    await grabber.addSelected(null);
    expect(api.calls.filter((c) => c.cmd === "add_url").at(-1)?.args).not.toHaveProperty("dir");
  });
});

describe("Archive zusammenfassen", () => {
  type Dl = Awaited<ReturnType<typeof load>>["dl"];
  const key = (k: string, mods = {}) => ({ key: k, ctrlKey: false, shiftKey: false, altKey: false, ...mods });
  const sent = (cmd: string) => api.calls.filter((c) => c.cmd === cmd).map((c) => c.args);
  const marked = (dl: Dl) => [...dl.marked].sort((a, b) => a - b);
  const shown = (dl: Dl) => dl.rows.map((r) => r.id);
  const actions = (dl: Dl) => dl.menu?.entries.flat().map((e) => e.id);
  /** 1 einzeln, 2 bis 4 ein Paket, 5 einzeln */
  const list = (...states: Item["state"][]) =>
    ["x.bin", "a.part1.rar", "a.part2.rar", "a.part3.rar", "y.bin"].map((name, i) => ({ ...item(i + 1, states[i] ?? "queued", name), position: i + 1 }));
  const grouped = async (items: Item[]) => {
    const { dl } = await load(items);
    if (!dl.grouping) dl.toggleGrouping();
    dl.trimSelection();
    return dl;
  };
  const core = (args: Args) => {
    const order = applyMove(queueOrder(rows), args.ids as number[], args.before as number | null);
    rows = rows.map((r) => ({ ...r, position: order.indexOf(r.id) + 1 }));
  };

  it("ist ab Werk an", async () => {
    const { dl } = await load(list());
    expect([dl.grouping, shown(dl)]).toEqual([true, [1, -1, 5]]);
  });

  it("eine Zeile je Archiv, ausgeschaltet die flache Liste", async () => {
    const dl = await grouped(list());
    expect(shown(dl)).toEqual([1, -1, 5]);
    expect(dl.visible).toHaveLength(5);
    dl.toggleFold(-1);
    expect(shown(dl)).toEqual([1, -1, 2, 3, 4, 5]);
    dl.toggleGrouping();
    expect(shown(dl)).toEqual([1, 2, 3, 4, 5]);
  });

  it("Suche und Filter: das Paket zeigt nur die passenden Teile", async () => {
    const dl = await grouped(list("queued", "done", "done"));
    dl.query = "part2";
    const [row] = dl.rows;
    expect(row.pack && [row.pack.parts.map((i) => i.id), row.pack.total]).toEqual([[3], 3]);
    dl.query = "";
    dl.filter = "done";
    expect(dl.rows.map((r) => r.pack?.parts.length)).toEqual([2]);
    expect(dl.counts.done).toBe(2);
  });

  it("Aufgeklapptes und der Schalter überleben den Neustart", async () => {
    const store = new Map<string, string>();
    vi.stubGlobal("localStorage", { getItem: (k: string) => store.get(k) ?? null, setItem: (k: string, v: string) => void store.set(k, v) });
    let dl = await grouped(list());
    dl.toggleFold(-1);
    dl = (await load(list())).dl;
    expect([dl.grouping, shown(dl)]).toEqual([true, [1, -1, 2, 3, 4, 5]]);
    dl.toggleGrouping();
    dl = (await load(list())).dl;
    expect(dl.grouping).toBe(false);
    // Aus- und wieder einschalten vergisst nichts
    dl.toggleGrouping();
    expect(shown(dl)).toHaveLength(6);
    dl.toggleFold(-1);
    expect(store.get("velo.packs")).toBe('{"on":true,"open":[]}');
    vi.unstubAllGlobals();
  });

  it("Pfeiltasten: auf und zu, vom Teil aus zurück zum Paket", async () => {
    const dl = await grouped(list());
    expect(dl.fold("open")).toBe(false);
    dl.click(-1);
    expect(dl.fold("close")).toBe(false);
    expect(dl.fold("open")).toBe(true);
    expect([marked(dl), shown(dl).length]).toEqual([[2, 3, 4], 6]);
    dl.selectByKey(key("ArrowDown"));
    dl.selectByKey(key("ArrowDown"));
    expect([dl.selected, marked(dl)]).toEqual([3, [3]]);
    expect(dl.fold("open")).toBe(false);
    expect(dl.fold("close")).toBe(true);
    expect([dl.selected, marked(dl), dl.reveal, shown(dl)]).toEqual([-1, [2, 3, 4], { id: -1 }, [1, -1, 5]]);
    // Zeile im Fokus, die nicht ausgewählt ist
    dl.click(1);
    expect(dl.fold("open", -1)).toBe(true);
    expect(marked(dl)).toEqual([1]);
  });

  it("Zuklappen macht aus einem markierten Teil das ganze Paket", async () => {
    const dl = await grouped(list());
    dl.toggleFold(-1);
    dl.click(3);
    dl.toggleFold(-1);
    expect([dl.selected, marked(dl), dl.markedPack?.id]).toEqual([-1, [2, 3, 4], -1]);
  });

  it("markedPack: nur, wenn genau das Paket markiert ist", async () => {
    const dl = await grouped(list());
    dl.click(-1);
    expect([dl.markedPack?.name, dl.multi, dl.selectedItem, dl.markState(-1)]).toEqual(["a.rar", true, null, "all"]);
    dl.click(5, { ctrlKey: true });
    expect(dl.markedPack).toBeNull();
    dl.toggleFold(-1);
    dl.click(3);
    expect([dl.markedPack, dl.markState(-1), dl.selectedItem?.id]).toEqual([null, "some", 3]);
    dl.query = "part3";
    dl.click(4);
    expect(dl.markedPack).toBeNull();
    dl.click(-1);
    expect(dl.markedPack?.parts.map((i) => i.id)).toEqual([4]);
  });

  it("Pausieren und Fortsetzen gelten für alle Teile", async () => {
    const dl = await grouped(list("queued", "running", "queued", "paused"));
    dl.click(-1);
    await dl.togglePause();
    expect(sent("pause_items")).toEqual([{ ids: [2, 3] }]);
    await dl.activate();
    expect(sent("resume_items")).toEqual([{ ids: [4] }]);
  });

  it("Enter öffnet nie einen Teil", async () => {
    const dl = await grouped(list("queued", "done", "done", "done"));
    dl.query = "part2";
    dl.click(-1);
    await dl.activate();
    expect(count("open_file")).toBe(0);
  });

  it("Entfernen nimmt alle Teile mit, die nächste Zeile rückt nach", async () => {
    const dl = await grouped(list());
    dl.click(-1);
    dl.removeSelected();
    expect([dl.selected, marked(dl)]).toEqual([5, [5]]);
    await flush();
    expect(sent("remove_items")).toEqual([{ ids: [2, 3, 4], files: "keep" }]);
  });

  it("bleibt nach dem Entfernen nur ein Teil, ist er ausgewählt", async () => {
    const dl = await grouped(list());
    dl.toggleFold(-1);
    dl.click(-1);
    dl.click(4, { ctrlKey: true });
    expect([dl.selected, marked(dl)]).toEqual([-1, [2, 3]]);
    dl.removeSelected();
    expect([dl.selected, marked(dl), shown(dl)]).toEqual([4, [4], [1, 4, 5]]);
  });

  it("Verschieben: das Paket als Block, andere am Paket vorbei", async () => {
    const dl = await grouped(list());
    api.handlers.reorder = core;
    dl.click(-1);
    await dl.move(dl.markedItems.map((i) => i.id), "up");
    expect([shown(dl), dl.reveal]).toEqual([[-1, 1, 5], { id: -1 }]);
    await dl.move([5], "up");
    await dl.move([5], "up");
    expect(shown(dl)).toEqual([5, -1, 1]);
    expect(sent("reorder")).toEqual([{ ids: [2, 3, 4], before: 1 }, { ids: [5], before: 1 }, { ids: [5], before: 2 }]);
  });

  it("Ziehen: das Paket als Block, nichts fällt mitten hinein", async () => {
    const dl = await grouped(list("queued", "running"));
    api.handlers.reorder = core;
    dl.sort = { key: "added", reverse: true };
    // Teil 1 läuft, ziehbar sind die anderen
    expect(dl.startDrag(-1)).toBe(true);
    expect([...dl.drag!.ids]).toEqual([3, 4]);
    expect(shown(dl)).toEqual([-1, 1, 5]);
    await dl.endDrag(3);
    expect(sent("reorder")).toEqual([{ ids: [3, 4], before: null }]);
    rows = list();
    await dl.reload();
    dl.toggleFold(-1);
    expect(dl.startDrag(5)).toBe(true);
    // Zeilen: 1, Kopf, 2, 3, 4, 5
    await dl.endDrag(2);
    expect(shown(dl)).toEqual([1, 5, -1, 2, 3, 4]);
  });

  it("Menü: wirkt auf alle Teile, die Liste bleibt solange stehen", async () => {
    const dl = await grouped(list("queued", "done", "done", "done"));
    dl.openMenu({ x: 1, y: 2 }, -1);
    expect(dl.menu!.ids.sort()).toEqual([2, 3, 4]);
    expect(actions(dl)).toEqual(["fold", "folder", "extract", "reload", "relocate", "copy", "remove", "delete"]);
    const before = shown(dl);
    rows = list("done", "done", "done", "done");
    await dl.reload();
    expect(shown(dl)).toEqual(before);
    dl.openArchive(dl.menu!.ids);
    expect(dl.archiveOffers.map((o) => o.id)).toEqual([2]);
  });

  it("Menü eines nicht markierten Teils gilt nur für ihn", async () => {
    const dl = await grouped(list());
    dl.toggleFold(-1);
    dl.openMenu({ x: 1, y: 2 }, 3);
    expect(dl.menu!.ids).toEqual([3]);
    expect(actions(dl)).not.toContain("fold");
    expect(actions(dl)).toEqual(expect.arrayContaining(["archive", "top", "up", "down", "bottom"]));
    dl.menu = null;
    // alle Teile einzeln markiert: auch das ist das Paket
    dl.click(2);
    dl.click(4, { shiftKey: true });
    dl.openMenu({ x: 1, y: 2 }, 3);
    expect([dl.selected, dl.markedPack?.id, actions(dl)![0]]).toEqual([4, -1, "fold"]);
    dl.menu = null;
    dl.click(3);
    // halb markiert: der Rechtsklick auf den Kopf nimmt alle
    dl.openMenu({ x: 1, y: 2 }, -1);
    expect(dl.menu!.ids).toEqual([2, 3, 4]);
  });

  it("bleibt nur ein Teil markiert, gilt er als ausgewählt", async () => {
    const dl = await grouped(list("queued", "done", "done", "done"));
    dl.toggleFold(-1);
    dl.click(-1);
    dl.click(2, { ctrlKey: true });
    dl.click(3, { ctrlKey: true });
    expect([dl.selectedItem?.id, dl.markedPack]).toEqual([4, null]);
    await dl.activate();
    expect(sent("open_file")).toEqual([{ id: 4 }]);
  });

  it("Suche nach dem Namen, den die Paketzeile zeigt", async () => {
    const dl = await grouped(list());
    dl.query = "a.rar";
    expect([shown(dl), dl.visible.length]).toEqual([[-1], 3]);
    dl.query = "a.rar part2";
    expect(dl.visible.map((i) => i.id)).toEqual([3]);
    // Einzeln steht dieser Name nirgends
    dl.query = "a.rar";
    dl.toggleGrouping();
    expect(dl.visible).toEqual([]);
  });

  it("ein aufgeklapptes Paket bleibt es nach dem Umzug in einen anderen Ordner", async () => {
    const dl = await grouped(list());
    dl.toggleFold(-1);
    const moveTo = async (...ids: number[]) => {
      rows = rows.map((r) => (ids.includes(r.id) ? { ...r, path: `D:/B/${r.filename}` } : r));
      await dl.reload();
    };
    const packs = () => dl.rows.flatMap((r) => (r.pack ? [[r.pack.parts.length, r.open]] : []));
    await moveTo(2);
    expect(packs()).toEqual([[2, true]]);
    await moveTo(3);
    expect(packs()).toEqual([[2, true]]);
    // Zugeklappt ist zugeklappt, auch wenn noch ein Teil nachkommt
    dl.toggleFold(dl.rows.find((r) => r.pack)!.id);
    await moveTo(4);
    expect(packs()).toEqual([[3, false]]);
  });

  it("ein zugeklapptes Paket bleibt beim Umzug zu", async () => {
    const dl = await grouped(list());
    rows = rows.map((r) => ({ ...r, path: `D:/B/${r.filename}` }));
    await dl.reload();
    expect(shown(dl)).toHaveLength(3);
  });

  it("Ladendes Paket: andere Zeilen gehen sichtbar aneinander vorbei", async () => {
    const dl = await grouped(list("queued", "running"));
    api.handlers.reorder = core;
    expect(shown(dl)).toEqual([-1, 1, 5]);
    await dl.move([5], "up");
    expect(shown(dl)).toEqual([-1, 5, 1]);
    dl.startDrag(1);
    await dl.endDrag(0);
    expect(shown(dl)).toEqual([-1, 1, 5]);
  });

  it("Tastaturrahmen auf dem Kopf eines halb markierten Pakets: die Taste gilt dem Paket", async () => {
    const dl = await grouped(list());
    dl.toggleFold(-1);
    dl.click(3);
    expect(dl.rowForKey({ id: -1, self: true }, -1)).toBe(-1);
    // ohne Rahmen gilt die Auswahl
    expect(dl.rowForKey({ id: -1, self: true }, null)).toBeNull();
    dl.click(-1);
    expect(dl.rowForKey({ id: -1, self: true }, -1)).toBeNull();
  });

  it("unfinishedPacks kennt alle Teile, egal was Filter und Suche zeigen", async () => {
    const dl = await grouped(list("queued", "done", "done", "running"));
    expect([...dl.unfinishedPacks]).toEqual([-1]);
    dl.filter = "done";
    expect([...dl.unfinishedPacks]).toEqual([-1]);
    dl.items[3].state = "done";
    expect(dl.unfinishedPacks.size).toBe(0);
    dl.query = "part2";
    expect(dl.unfinishedPacks.size).toBe(0);
  });
});
