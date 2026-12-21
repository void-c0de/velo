// Ablauf der Download-Uebernahme gegen einen nachgebauten Browser.
import { afterEach, describe, expect, it, vi } from "vitest";

const T = "0123456789abcdef0123456789abcdef";
const PAGE = "https://h.example/datei";
const BLOCKED = { ok: false, blocked: true, error: "VPN fehlt" };
const NO_JOB = { ok: false, error: "Unbekannter Auftrag" };
const isCheck = (m) => m.cmd === "job" && m.event === "clicked" && m.token === "";

const event = () => {
  const list = [];
  return { list, addListener: (f, ...rest) => list.push(Object.assign(f, { rest })), emit: (...a) => Promise.all(list.map((f) => f(...a))) };
};
const area = (data) => ({
  data,
  get: async (q) => {
    if (typeof q === "string") return q in data ? { [q]: structuredClone(data[q]) } : {};
    return Object.fromEntries(Object.entries(q).map(([k, v]) => [k, structuredClone(data[k] ?? v)]));
  },
  set: async (o) => void Object.assign(data, structuredClone(o)),
});

/** Startet background.js. `host(msg)` beantwortet Anfragen; wirft er, ist der Host-Prozess weg. */
async function start({ firefox = true, host = (m) => (isCheck(m) ? NO_JOB : { ok: true }), jobs = {}, local = {}, items = [], disk = "1.0.0", session = {}, tabs = [{ id: 1, windowId: 1, url: PAGE }, { id: 2, windowId: 1, url: "https://andere.example/" }], beforeReply = null, keep = null } = {}) {
  const sent = [];
  const calls = [];
  const note = (name, ...a) => calls.push([name, ...a]);
  const dl = new Map(items.map((i) => [i.id, i]));
  const running = (id) => {
    const i = dl.get(id);
    if (i?.state !== "in_progress") throw new Error(`Download ${id} läuft nicht`);
    return i;
  };
  const api = {
    env: { host, keep, disk },
    runtime: {
      id: "velo@velo.app",
      onInstalled: event(), onStartup: event(), onMessage: event(), onUpdateAvailable: event(),
      getManifest: () => ({ version: "1.0.0" }),
      getURL: (p) => `chrome-extension://velo/${p}`,
      reload: () => note("reload"),
      sendNativeMessage: async (_, m) => {
        sent.push(m);
        await beforeReply?.(m);
        // Ohne eigene Antwort liegt am Ziel keine alte Datei
        if (m.cmd === "keep") return api.env.keep?.(m) ?? { ok: false, error: "Dort liegt keine Datei." };
        return api.env.host(m);
      },
      ...(firefox ? { getBrowserInfo() {} } : {}),
    },
    storage: { local: area({ ...local }), session: area({ jobs, geprueft: true, ...session }) },
    contextMenus: { removeAll() {}, create() {}, onClicked: event() },
    action: { setBadgeBackgroundColor: async () => {}, setBadgeText: async (o) => note("badge", o.text), setTitle: async (o) => note("title", o.title) },
    cookies: { getAll: async () => [] },
    windows: { update: async () => {} },
    webRequest: { onHeadersReceived: event() },
    scripting: { executeScript: async (o) => (note("script", o.files?.[0] ?? "func", o.target.tabId), [{ result: api.env.script ?? true }]) },
    tabs: {
      onUpdated: event(), onCreated: event(), onRemoved: event(),
      query: async (q) => tabs.filter((t) => q.windowId === undefined || t.windowId === q.windowId),
      get: async (id) => tabs.find((t) => t.id === id) ?? Promise.reject(new Error("weg")),
      update: async (id, o) => (note("tab", id, o), tabs.find((t) => t.id === id)),
      remove: async (id) => note("closeTab", id),
      sendMessage: async (id, m) => note("tell", id, m),
    },
    downloads: {
      onCreated: event(), onChanged: event(),
      search: async (q) => [...dl.values()].filter((i) => (q.id === undefined || i.id === q.id) && (!q.state || i.state === q.state)).map((i) => ({ ...i })),
      cancel: async (id) => {
        if (firefox && dl.get(id)?.state === "complete") throw new Error("schon fertig");
        note("cancel", id);
        if (dl.get(id)?.state === "in_progress") dl.get(id).state = "interrupted";
      },
      pause: async (id) => ((running(id).paused = true), note("pause", id)),
      resume: async (id) => ((dl.get(id).paused = false), note("resume", id)),
      erase: async ({ id }) => (note("erase", id), dl.delete(id)),
      removeFile: async (id) => note("removeFile", id),
      download: async (o) => {
        note("download", o);
        if (api.env.refuse?.(o)) throw new Error("Invalid filename");
        dl.set(900, { id: 900, url: o.url, filename: `C:\\Downloads\\${o.filename ?? "x"}`, state: "in_progress" });
        return 900;
      },
    },
  };
  delete globalThis.browser;
  delete globalThis.chrome;
  globalThis[firefox ? "browser" : "chrome"] = api;
  const net = globalThis.fetch;
  vi.stubGlobal("fetch", async (url, o) => (String(url) === "chrome-extension://velo/manifest.json" ? { json: async () => JSON.parse(api.env.disk.startsWith("{") ? api.env.disk : `{"version":"${api.env.disk}"}`) } : net(url, o)));
  vi.resetModules();
  await import("./background.js");
  await settle();
  return {
    api, sent, calls, dl,
    names: () => calls.map((c) => c[0]),
    did: (name) => calls.filter((c) => c[0] === name),
    /** Neuer Browser-Download wie vom Browser gemeldet */
    async create(o) {
      const i = { id: 10, url: "https://cdn.example/a.zip", filename: "C:\\Downloads\\a.zip", mime: "", totalBytes: 5_000_000, state: "in_progress", paused: false, ...o };
      dl.set(i.id, i);
      await api.downloads.onCreated.emit({ ...i });
      await settle();
      return i;
    },
    answer: (o) => api.webRequest.onHeadersReceived.emit({ url: "https://cdn.example/a.zip", method: "GET", tabId: 2, statusCode: 200, type: "main_frame", ...o, responseHeaders: [{ name: "Content-Type", value: o?.mime ?? "application/zip" }, ...(o?.disposition ? [{ name: "content-disposition", value: o.disposition }] : [])] }),
    message: (msg, tab = 1) => new Promise((reply) => api.runtime.onMessage.list[0](msg, tab ? { tab: { id: tab } } : {}, reply)),
  };
}
const settle = async () => {
  for (let i = 0; i < 40; i++) await new Promise((r) => setImmediate(r));
};
const job = (o) => ({ key: "1", token: T, sites: ["h.example"], page: PAGE, clickedAt: Date.now(), until: Date.now() + 60_000, ...o });
const down = () => BLOCKED;
const dead = () => {
  throw new Error("An unexpected error occurred");
};

afterEach(() => {
  vi.unstubAllGlobals();
  delete globalThis.browser;
  delete globalThis.chrome;
});

describe("Eigene Updates", () => {
  const pass = async (s) => {
    for (let i = 0; i < s; i++) {
      vi.advanceTimersByTime(1000);
      await settle();
    }
  };
  const fake = () => vi.useFakeTimers({ toFake: ["setTimeout", "clearTimeout", "setInterval", "clearInterval", "Date"] });
  afterEach(() => void vi.useRealTimers());

  it("Chromium: liegt im Ordner eine neuere Fassung, lädt sie sich neu", async () => {
    fake();
    for (const [disk, times] of [["1.0.1", 1], ["1.0.0", 0], ["0.9.9", 0], ["1.0.10", 1], ["{halb", 0]]) {
      const b = await start({ firefox: false, disk });
      await pass(20);
      expect(b.did("reload").length, disk).toBe(times);
    }
  });
  it("Chromium: merkt ein Velo-Update auch, während der Browser läuft", async () => {
    fake();
    const b = await start({ firefox: false });
    await pass(20);
    b.api.env.disk = "1.0.1";
    vi.advanceTimersByTime(31 * 60_000);
    await settle();
    await pass(20);
    expect(b.did("reload").length).toBe(1);
  });
  it("Chromium: hilft das Neuladen nicht, bleibt es bei einem Versuch am Tag", async () => {
    fake();
    const a = await start({ firefox: false, disk: "1.0.1" });
    await pass(20);
    const b = await start({ firefox: false, disk: "1.0.1", local: a.api.storage.local.data });
    await pass(20);
    expect([a, b].map((x) => x.did("reload").length)).toEqual([1, 0]);
  });
  it("wartet, solange ein Auftrag oder Download läuft", async () => {
    fake();
    const b = await start({ firefox: false, disk: "1.0.1", jobs: { 1: job({ until: Date.now() + 3_600_000 }) }, items: [{ id: 5, url: "https://a.de/x", state: "in_progress", paused: false }] });
    await pass(30);
    expect(b.did("reload")).toEqual([]);
    // Beendet der Browser das Skript jetzt, darf der Versuch nicht schon zaehlen
    expect(b.api.storage.local.data.reloaded).toBeUndefined();
    b.api.storage.session.data.jobs = {};
    await pass(10);
    expect(b.did("reload")).toEqual([]);
    b.dl.get(5).state = "complete";
    await pass(10);
    expect(b.did("reload").length).toBe(1);
  });
  it("unterbricht keine Übergabe an Velo", async () => {
    fake();
    let answer;
    const b = await start({ firefox: false, disk: "1.0.1", host: (m) => (m.cmd === "download" ? new Promise((r) => (answer = r)) : NO_JOB) });
    b.create({}); // endet erst mit der Antwort von Velo
    await pass(30);
    expect(b.did("reload")).toEqual([]);
    answer({ ok: true });
    await settle();
    await pass(10);
    expect(b.did("reload").length).toBe(1);
  });
  it("Firefox: übernimmt ein Update erst, wenn nichts mehr läuft", async () => {
    fake();
    const b = await start({ jobs: { 1: job({ until: Date.now() + 3_600_000 }) }, disk: "1.0.1" });
    await pass(20);
    expect(b.did("reload")).toEqual([]);
    b.api.runtime.onUpdateAvailable.emit({ version: "1.0.1" });
    await pass(20);
    expect(b.did("reload")).toEqual([]);
    b.api.storage.session.data.jobs = {};
    await pass(10);
    expect(b.did("reload").length).toBe(1);
    // Firefox hat das Skript zwischendurch beendet
    const c = await start({ session: { update: true } });
    await pass(10);
    expect(c.did("reload").length).toBe(1);
  });
});

describe("„Ersetzen“ im Browser", () => {
  const there = (m) => (isCheck(m) ? NO_JOB : { ok: true });
  it("Velo schützt die alte Datei vor dem Abbruch und ersetzt genau sie", async () => {
    let cancelled;
    const b = await start({ host: there, keep: () => ({ ok: true }), beforeReply: (m) => void (m.cmd === "keep" && (cancelled = b.did("cancel").length)) });
    await b.create({ filename: "F:\\Spiele\\a.zip", startTime: "2026-12-20T01:00:00Z" });
    expect(b.sent.map((m) => m.cmd)).toEqual(["keep", "download"]);
    expect(b.sent[0]).toMatchObject({ path: "F:\\Spiele\\a.zip", since: Date.parse("2026-12-20T01:00:00Z") });
    expect(cancelled).toBe(0);
    expect(b.sent[1].target).toBe("F:\\Spiele\\a.zip");
  });
  it("liegt dort nichts, läuft alles wie sonst", async () => {
    for (const keep of [() => ({ ok: false, error: "Dort liegt keine Datei." }), dead]) {
      const b = await start({ host: there, keep });
      await b.create({});
      expect(b.sent.at(-1)).toMatchObject({ cmd: "download", target: null });
    }
  });
  it("weicht der Browser auf „(1)“ aus, wird nichts ersetzt", async () => {
    const b = await start({ host: there, keep: () => ({ ok: true }) });
    await b.answer({ disposition: 'attachment; filename="a.zip"' });
    await b.create({ tabId: 2, filename: "C:\\Downloads\\a(1).zip" });
    expect(b.sent.some((m) => m.cmd === "keep")).toBe(false);
    expect(b.sent.at(-1)).toMatchObject({ filename: "a.zip", target: null });
  });
  it("war der Browser schneller fertig, bleibt seine Datei", async () => {
    const b = await start({ host: there, jobs: { 1: job() }, keep: () => ((b.dl.get(10).state = "complete"), { ok: true }) });
    await b.create({ url: "https://h.example/a.zip", referrer: PAGE + "#velo-job=" + T });
    expect(b.sent.some((m) => m.cmd === "download")).toBe(false);
    expect(b.did("removeFile")).toHaveLength(0);
  });
});

describe("Herkunftsseite", () => {
  const sentPage = (b) => b.sent.find((m) => m.cmd === "download");
  const page = "https://forum.example/thema?id=7";
  for (const firefox of [true, false]) {
    const name = firefox ? "Firefox" : "Chromium";
    it(`${name}: geht nur an Velo, der Referer bleibt gekürzt`, async () => {
      const b = await start({ firefox });
      await b.create({ referrer: page });
      expect(sentPage(b).page).toBe(page);
      expect(sentPage(b).headers).toContainEqual(["Referer", "https://forum.example/"]);
    });
    it(`${name}: gekürzter Referer: die Adresse des Tabs zählt`, async () => {
      const b = await start({ firefox, tabs: [{ id: 2, windowId: 1, url: page }] });
      await b.answer();
      await b.create({ referrer: "https://forum.example/" });
      expect(sentPage(b).page).toBe(page);
    });
    it(`${name}: Tab schon zu: der Download geht trotzdem an Velo`, async () => {
      const b = await start({ firefox, tabs: [] });
      await b.answer();
      await b.create({});
      expect(sentPage(b)).toMatchObject({ page: null });
    });
    it(`${name}: aus privaten Fenstern geht keine Seite mit`, async () => {
      const b = await start({ firefox, tabs: [{ id: 2, windowId: 1, url: page, incognito: true }] });
      await b.answer();
      await b.create({ incognito: true, referrer: page });
      expect(sentPage(b)).toMatchObject({ page: null });
    });
  }
  it("die Kennung von Velo steht nicht in der Seite", async () => {
    const b = await start({ jobs: { 1: job() } });
    await b.create({ url: "https://h.example/a.zip", referrer: PAGE + "#velo-job=" + T });
    expect(sentPage(b)).toMatchObject({ job: T, page: PAGE });
  });
});

describe("VPN fehlt: der Browser lädt nichts selbst", () => {
  const other = { url: "https://a.example/brief.docx", filename: "C:\\Downloads\\brief.docx" };
  for (const firefox of [true, false]) {
    const name = firefox ? "Firefox" : "Chromium";
    it(`${name}: auch Downloads, die Velo nicht übernimmt`, async () => {
      const b = await start({ firefox, host: down });
      await b.create(other);
      expect(b.sent.every(isCheck)).toBe(true);
      expect(b.did("cancel")).toHaveLength(1);
      expect(b.did("download")).toHaveLength(0);
      expect(b.did("title")[0][1]).toContain("VPN fehlt");
    });
    it(`${name}: auch bei ausgeschalteter Übernahme, Ausnahme-Hosts und fremden Erweiterungen`, async () => {
      for (const [local, o] of [[{ takeover: false }, {}], [{ skipHosts: "cdn.example" }, {}], [{}, { byExtensionId: "fremd" }]]) {
        const b = await start({ firefox, host: down, local });
        await b.create(o);
        expect(b.did("cancel")).toHaveLength(1);
      }
    });
    it(`${name}: mit VPN läuft der Download im Browser weiter`, async () => {
      const b = await start({ firefox });
      const i = await b.create(other);
      expect(b.sent).toHaveLength(1);
      expect(b.did("cancel")).toHaveLength(0);
      expect(i).toMatchObject({ state: "in_progress", paused: false });
    });
    it(`${name}: kleine Datei schon fertig: wird entfernt und gemeldet`, async () => {
      for (const o of [other, {}]) {
        const b = await start({ firefox, host: down });
        await b.create({ ...o, state: "complete" });
        expect(b.did("removeFile")).toHaveLength(1);
        expect(b.did("title")[0][1]).toContain("VPN fehlt");
      }
    });
  }
  it("Chromium hält den Download an, bis Velo geantwortet hat", async () => {
    let paused;
    const b = await start({ firefox: false, host: () => NO_JOB, beforeReply: () => void (paused = b.dl.get(10).paused) });
    await b.create(other);
    expect(paused).toBe(true);
    expect(b.dl.get(10).paused).toBe(false);
  });
  it("Firefox: die Antwort des Servers wartet auf Velo und wird sonst verworfen", async () => {
    const b = await start({ host: down });
    expect(b.api.webRequest.onHeadersReceived.list[0].rest[1]).toContain("blocking");
    expect(await b.answer()).toEqual([{ cancel: true }]);
    expect(await b.answer({ mime: "text/html" })).toEqual([undefined]);
    b.api.env.host = () => NO_JOB;
    expect((await b.answer())[0]?.cancel).toBeFalsy();
  });
  it("Chromium beobachtet nur (blockieren ist dort verboten)", async () => {
    const b = await start({ firefox: false });
    expect(b.api.webRequest.onHeadersReceived.list[0].rest[1]).not.toContain("blocking");
  });
  it("Fortsetzen und Erneut versuchen: angehalten, ohne den Teil zu löschen", async () => {
    const i = { id: 5, url: "https://a.example/x.r00", filename: "", state: "in_progress", paused: false };
    for (const delta of [{ state: { current: "in_progress" } }, { paused: { previous: true, current: false } }]) {
      const b = await start({ host: down, items: [{ ...i }] });
      await b.api.downloads.onChanged.emit({ id: 5, ...delta });
      expect(b.names()).toContain("pause");
      expect(b.did("cancel")).toHaveLength(0);
    }
    const b = await start({ items: [{ ...i }] });
    await b.api.downloads.onChanged.emit({ id: 5, state: { current: "in_progress" } });
    expect(b.did("pause")).toHaveLength(0);
    await b.api.downloads.onChanged.emit({ id: 5, state: { current: "complete" } });
    expect(b.sent).toHaveLength(1);
  });
  it("beim Browser-Start fortgesetzte Downloads werden geprüft", async () => {
    const i = { id: 5, url: "https://a.example/x.r00", filename: "", state: "in_progress", paused: false };
    const b = await start({ host: down, items: [i] });
    expect(b.sent).toHaveLength(0); // in dieser Sitzung schon geprueft
    b.api.storage.session.data.geprueft = false;
    vi.resetModules();
    await import("./background.js");
    await settle();
    expect(b.did("pause")).toEqual([["pause", 5]]);
  });
  it("Rechtsklick auf einen Knopf: erst fragen, dann klicken", async () => {
    const b = await start({ host: down });
    await b.api.contextMenus.onClicked.emit({ menuItemId: "velo", pageUrl: PAGE }, { id: 1, url: PAGE });
    expect(b.did("script")).toHaveLength(1); // nur die Suche nach dem Knopf
    expect(b.did("title")[0][1]).toContain("VPN fehlt");
    expect(b.api.storage.session.data.jobs).toEqual({});
  });
  it("Pop-up-Prüfung fragt erst Velo, dann den fremden Server", async () => {
    const fetched = vi.fn(async () => new Response("", { headers: { "content-type": "application/zip" } }));
    vi.stubGlobal("fetch", fetched);
    const b = await start({ host: down, jobs: { 1: job() } });
    expect(await b.message({ type: "is-file", url: "https://cdn.example/x" })).toBe(false);
    expect(fetched).not.toHaveBeenCalled();
    await settle();
    expect(b.did("closeTab")).toEqual([["closeTab", 1]]);
  });
  it("letzter Tab im Fenster wird geleert statt offen gelassen", async () => {
    const b = await start({ host: down, jobs: { 1: job() }, tabs: [{ id: 1, windowId: 1, url: PAGE }] });
    expect(await b.message({ type: "job", event: "working" })).toEqual({ stop: true });
    await settle();
    expect(b.did("tab")).toEqual([["tab", 1, { url: "about:blank" }]]);
    expect(b.did("closeTab")).toHaveLength(0);
  });
});

describe("Host antwortet nicht", () => {
  it("VPN war gewählt: gesperrt", async () => {
    for (const host of [dead, () => undefined]) {
      const b = await start({ host: down });
      await b.create({ url: "https://a.example/x.docx", filename: "x.docx" });
      b.api.env.host = host;
      await b.create({ id: 11 });
      expect(b.did("download")).toHaveLength(0);
      expect(b.dl.get(11)?.state ?? "interrupted").toBe("interrupted");
      expect(b.did("title").at(-1)[1]).toMatch(/VPN/);
    }
  });
  it("kein VPN gewählt: der Browser lädt selbst", async () => {
    const b = await start({ host: dead });
    await b.create();
    expect(b.did("download")).toHaveLength(1);
  });
  // So antwortet velo-host, wenn Velo aus ist und sich nicht starten lässt
  it("Velo aus, VPN gewählt und nicht verbunden: der Browser lädt nicht", async () => {
    const b = await start({ host: () => ({ ok: false, error: "In Velo ist ein VPN gewählt, aber Velo ist nicht erreichbar.", blocked: true, vpn: true }) });
    await b.create();
    expect(b.did("download")).toHaveLength(0);
    expect(b.did("title").at(-1)[1]).toMatch(/VPN/);
    expect(b.api.storage.local.data.vpn).toBe(true);
  });
  it("Velo aus, VPN verbunden: der Browser lädt, die Wahl bleibt gemerkt", async () => {
    const b = await start({ host: () => ({ ok: false, error: "Velo läuft nicht", vpn: true }) });
    await b.message({ type: "ping" }, null);
    await b.create();
    expect(b.did("download")).toHaveLength(1);
    b.api.env.host = dead;
    expect(await b.message({ type: "ping" }, null)).toMatchObject({ ok: false, blocked: true, gone: true });
  });
  // So antwortet velo-host, wenn er Velos Einstellungen nicht lesen kann
  it("Velo aus, VPN-Wahl unbekannt: es gilt der letzte bekannte Stand", async () => {
    const host = () => ({ ok: false, error: "Konnte Velo nicht starten (velo.exe): Datei nicht gefunden", unsure: true });
    const b = await start({ local: { vpn: true }, host });
    expect(await b.message({ type: "ping" }, null)).toMatchObject({ ok: false, blocked: true, gone: true, error: expect.stringContaining("Konnte Velo nicht starten") });
    await b.create();
    expect(b.did("download")).toHaveLength(0);
    expect(b.api.storage.local.data.vpn).toBe(true);
    // Nie eins gewählt: nie gesperrt
    const c = await start({ host });
    await c.create();
    expect(c.did("download")).toHaveLength(1);
  });
  it("Velo aus und nicht gesperrt: die gemerkte Wahl ist überholt", async () => {
    const b = await start({ local: { vpn: true }, host: () => ({ ok: false, error: "Velo läuft nicht" }) });
    await b.message({ type: "ping" }, null);
    expect(b.api.storage.local.data.vpn).toBe(false);
  });
  it("meldet sich bei Velo und lässt den gemerkten VPN-Stand in Ruhe", async () => {
    const b = await start({ local: { vpn: true }, host: () => ({ ok: false, error: "Velo läuft nicht" }) });
    const greetings = () => b.sent.filter((m) => m.cmd === "ping");
    expect(greetings()).toHaveLength(0);
    await b.api.runtime.onStartup.emit();
    await b.api.runtime.onInstalled.emit({ reason: "install" });
    await settle();
    expect(greetings()).toHaveLength(2);
    expect(greetings()[0]).toHaveProperty("from");
    expect(b.api.storage.local.data.vpn).toBe(true);
    b.api.env.host = dead;
    await b.api.runtime.onStartup.emit();
    await settle();
    // Im Popup mit Absender, nicht mit dem der Nachricht
    await b.message({ type: "ping" }, null);
    expect(b.sent.at(-1).from).not.toHaveProperty("tab");
  });
  it("Nutzer kann die Sperre im Popup aufheben (Velo deinstalliert)", async () => {
    const b = await start({ local: { vpn: true }, host: dead });
    expect(await b.message({ type: "ping" }, null)).toMatchObject({ ok: false, blocked: true, gone: true });
    await b.message({ type: "vpn-vergessen" }, null);
    expect((await b.message({ type: "ping" }, null)).blocked).toBeFalsy();
  });
});

describe("Velo lehnt ab: nichts geht verloren", () => {
  const no = (m) => (m.cmd === "download" ? { ok: false, error: "HTTP 403" } : { ok: true });
  it("fertige Datei eines Auftrags bleibt liegen, bis Velo zugesagt hat", async () => {
    let early;
    const b = await start({ host: no, jobs: { 1: job() }, beforeReply: (m) => m.cmd === "download" && (early = b.did("removeFile").length) });
    await b.create({ state: "complete", referrer: PAGE });
    expect(early).toBe(0);
    expect(b.did("removeFile")).toHaveLength(0);
    expect(b.did("erase")).toHaveLength(0);
    expect(b.did("download")).toHaveLength(0);
  });
  it("Firefox: kleine Datei eines Auftrags erst fertig laden lassen, ein Abbruch wäre endgültig", async () => {
    const b = await start({ host: no, jobs: { 1: job() } });
    const made = b.create({ totalBytes: 1000, referrer: PAGE });
    setTimeout(() => (b.dl.get(10).state = "complete"), 150);
    await made;
    expect(b.sent.some((m) => m.cmd === "download")).toBe(true);
    expect(b.did("cancel")).toHaveLength(0);
    expect(b.did("removeFile")).toHaveLength(0);
    expect(b.did("download")).toHaveLength(0);
  });
  it("Firefox: große oder stockende Dateien werden trotzdem übergeben", async () => {
    for (const totalBytes of [5_000_000, 1000, -1]) {
      const b = await start({ jobs: { 1: job() } });
      const from = Date.now();
      await b.create({ totalBytes, referrer: PAGE });
      expect(b.did("cancel")).toHaveLength(1);
      expect(b.sent.at(-1)).toMatchObject({ cmd: "download", job: T });
      if (totalBytes > 1e6) expect(Date.now() - from).toBeLessThan(1000);
    }
  });
  it("nach der Zusage kommt die Datei des Browsers weg", async () => {
    const b = await start({ jobs: { 1: job() } });
    await b.create({ state: "complete", referrer: PAGE });
    expect(b.sent.at(-1)).toMatchObject({ cmd: "download", job: T });
    expect(b.did("removeFile")).toHaveLength(1);
  });
  it("Chromium setzt denselben Download fort statt neu zu laden", async () => {
    const b = await start({ firefox: false, host: no });
    await b.create();
    expect(b.did("resume")).toHaveLength(1);
    expect(b.did("download")).toHaveLength(0);
    expect(b.did("cancel")).toHaveLength(0);
  });
  it("zweiter Klick auf dieselbe Adresse wird wieder geprüft", async () => {
    const b = await start({ host: no });
    await b.create();
    expect(b.did("download")).toHaveLength(1);
    b.api.env.host = down;
    await b.create({ id: 11 });
    expect(b.sent.filter((m) => m.cmd === "download")).toHaveLength(2);
    expect(b.did("download")).toHaveLength(1);
  });
  it("zweiter Versuch verzichtet nur auf den Namen, nie auf das private Fenster", async () => {
    const b = await start({ host: no });
    b.api.env.refuse = (o) => !!o.filename;
    await b.create({ incognito: true, referrer: "https://cdn.example/seite" });
    const [first, second] = b.did("download").map((c) => c[1]);
    expect(first.filename).toBe("a.zip");
    expect(second).toEqual({ url: first.url, incognito: true, headers: first.headers });
  });
  it("anderer Ordner als vorgesehen: steht in der Meldung", async () => {
    const b = await start({ host: no });
    await b.create({ filename: "D:\\Filme\\a.zip" });
    expect(b.did("title")[0][1]).toContain("C:\\Downloads");
    const c = await start({ host: no });
    await c.create();
    expect(c.did("title")[0][1]).not.toContain("C:\\Downloads");
  });
});

describe("Formulare (POST)", () => {
  it("bleiben im Browser, Velo könnte sie nicht wiederholen", async () => {
    for (const firefox of [true, false]) {
      const b = await start({ firefox });
      await b.answer({ method: "POST" });
      const i = await b.create();
      expect(b.sent.every((m) => m.cmd !== "download")).toBe(true);
      expect(i.state).toBe("in_progress");
    }
  });
  it("ohne VPN trotzdem nicht", async () => {
    const b = await start();
    await b.answer({ method: "POST" });
    b.api.env.host = down;
    await b.create();
    expect(b.did("cancel")).toHaveLength(1);
  });
  it("Auftrag endet, wenn der Browser die Datei behält", async () => {
    const b = await start({ jobs: { 1: job() }, host: () => ({ ok: true }) });
    await b.answer({ method: "POST", tabId: 1 });
    await b.create();
    expect(b.did("tell")).toContainEqual(["tell", 1, "velo-stop"]);
    expect(b.sent.at(-1)).toEqual({ cmd: "job", token: T, event: "closed" });
    expect(b.api.storage.session.data.jobs).toEqual({});
    expect(b.did("closeTab")).toHaveLength(0);
  });
});

describe("Zuordnung über den Tab", () => {
  it("Download aus einem anderen Tab gehört nicht zum Auftrag", async () => {
    const b = await start({ jobs: { 1: job() } });
    await b.answer({ url: "https://cdn.h.example/rechnung.txt", tabId: 2, mime: "application/octet-stream" });
    await b.create({ url: "https://cdn.h.example/rechnung.txt", filename: "rechnung.txt", referrer: "https://h.example/meine" });
    expect(b.sent.filter((m) => m.cmd === "download")).toHaveLength(0);
    expect(Object.keys(b.api.storage.session.data.jobs)).toEqual(["1"]);
  });
  it("Download aus einem Tab, den der Auftrag geöffnet hat, gehört dazu", async () => {
    const b = await start({ jobs: { 1: job() } });
    await b.api.tabs.onCreated.emit({ id: 7, openerTabId: 1 });
    await b.answer({ url: "https://fremd.example/x", tabId: 7, mime: "application/x-egal" });
    await b.create({ url: "https://fremd.example/x", filename: "x" });
    expect(b.sent.at(-1)).toMatchObject({ cmd: "download", job: T });
  });
  it("Auftrag ist in den neuen Tab gewandert, der Download startet im alten", async () => {
    const b = await start({ jobs: { 7: job({ key: "7" }) } });
    b.api.storage.session.data.kids = { 7: 2 };
    await b.answer({ url: "https://fremd.example/x", tabId: 2, mime: "application/x-egal" });
    await b.create({ url: "https://fremd.example/x", filename: "x" });
    expect(b.sent.at(-1)).toMatchObject({ cmd: "download", job: T });
  });
  it("Datei, die die Seite selbst baut: Browser speichert, Auftrag endet", async () => {
    const b = await start({ jobs: { 1: job() } });
    await b.create({ url: "blob:https://h.example/1-2", filename: "film.zip" });
    expect(b.did("tell")).toContainEqual(["tell", 1, "velo-stop"]);
    expect(b.sent).toEqual([{ cmd: "job", token: T, event: "closed" }]);
    expect(b.did("cancel")).toHaveLength(0);
  });
});

describe("Übergabe an Velo", () => {
  it("Name vom Server statt des hochgezählten, Referer wie beim Browser", async () => {
    const b = await start();
    await b.answer({ disposition: 'attachment; filename="film.zip"' });
    await b.create({ filename: "C:\\Downloads\\film(1).zip", referrer: "https://h.example/freigabe?token=GEHEIM" });
    const m = b.sent.at(-1);
    expect(m).toMatchObject({ cmd: "download", filename: "film.zip", dir: "C:\\Downloads" });
    expect(m.headers).toContainEqual(["Referer", "https://h.example/"]);
  });
  it("einzelner Link aus dem Menü: fremder Server erfährt nur die Herkunft", async () => {
    const b = await start();
    await b.api.contextMenus.onClicked.emit({ menuItemId: "velo", pageUrl: `${PAGE}?token=GEHEIM`, linkUrl: "https://cdn.example/a.zip" }, { id: 1 });
    expect(b.sent[0].headers).toContainEqual(["Referer", "https://h.example/"]);
  });
});

describe("Seiten von Velo", () => {
  const change = (b, url, status = "complete", tab = 1) => b.api.tabs.onUpdated.emit(tab, { url, status }, { id: tab, url, windowId: 1, status });
  it("nach einem Klick auf eine fremde Seite geraten: nicht weiterklicken, Nutzer entscheidet", async () => {
    const b = await start({ jobs: { 1: job() } });
    await change(b, "https://werbung.example/x");
    await settle();
    expect(b.did("script")).toHaveLength(0);
    expect(b.sent).toEqual([{ cmd: "job", token: T, event: "stuck" }]);
    expect(b.api.storage.session.data.jobs[1].sites).toEqual(["h.example"]);
  });
  it("lädt sich die fremde Seite immer neu, springt der Tab nicht jedes Mal nach vorn", async () => {
    const b = await start({ jobs: { 1: job() } });
    for (let i = 0; i < 3; i++) {
      await change(b, `https://werbung.example/${i}`);
      await settle();
    }
    expect(b.did("tab")).toHaveLength(1);
    expect(b.sent).toHaveLength(1);
  });
  it("Weiterleitung vor dem ersten Klick gehört dazu", async () => {
    const b = await start({ jobs: { 1: job({ clickedAt: 0 }) } });
    await change(b, "https://ziel.example/x");
    expect(b.did("script").map((c) => c[1])).toEqual(["opener.js", "resolver.js"]);
    expect(b.api.storage.session.data.jobs[1].sites).toEqual(["h.example", "ziel.example"]);
  });
  it("erfundene Kennungen: nicht beliebig viele Anfragen je Tab", async () => {
    const b = await start({ host: () => NO_JOB });
    const token = (i) => i.toString(16).padStart(32, "0");
    await Promise.all(Array.from({ length: 20 }, (_, i) => change(b, `${PAGE}#velo-job=${token(i)}`)));
    expect(b.sent).toHaveLength(1);
    for (let i = 20; i < 40; i++) await change(b, `${PAGE}#velo-job=${token(i)}`);
    expect(b.sent).toHaveLength(3);
    await change(b, `${PAGE}#velo-job=${token(99)}`, "complete", 2);
    expect(b.sent).toHaveLength(4);
  });
  it("Kennung bei fehlendem VPN: nur einen frisch von außen geöffneten Tab schließen", async () => {
    for (const fresh of [true, false]) {
      const b = await start({ host: down });
      b.api.env.script = fresh;
      await change(b, `${PAGE}#velo-job=${T}`);
      await settle();
      expect(b.did("closeTab")).toHaveLength(Number(fresh));
    }
  });
});

describe("Pop-up-Prüfung", () => {
  const ask = (b, url) => b.message({ type: "is-file", url });
  it("fragt zuerst nur die Kopfzeilen ab, damit Einmal-Links heil bleiben", async () => {
    const fetched = vi.fn(async () => new Response(null, { headers: { "content-type": "application/zip" } }));
    vi.stubGlobal("fetch", fetched);
    const b = await start({ jobs: { 1: job() }, host: () => ({ ok: true }) });
    expect(await ask(b, "https://cdn.example/x")).toBe(true);
    expect(fetched.mock.calls.map((c) => c[1].method)).toEqual(["HEAD"]);
    fetched.mockImplementation(async (_, o) => new Response(null, o.method === "HEAD" ? { status: 405 } : { headers: { "content-type": "application/zip" } }));
    expect(await ask(b, "https://cdn.example/y")).toBe(true);
    fetched.mockImplementation(async (_, o) => {
      if (o.method === "HEAD") throw new TypeError("Verbindung beendet");
      return new Response(null, { headers: { "content-type": "application/zip" } });
    });
    expect(await ask(b, "https://cdn.example/z")).toBe(true);
  });
  it("nie ins Heimnetz, außer der Auftrag liegt selbst dort", async () => {
    const fetched = vi.fn(async () => new Response(null, { headers: { "content-type": "application/zip" } }));
    vi.stubGlobal("fetch", fetched);
    const b = await start({ jobs: { 1: job() }, host: () => ({ ok: true }) });
    expect(await ask(b, "http://192.168.1.1/neustart")).toBe(false);
    expect(fetched).not.toHaveBeenCalled();
    const c = await start({ jobs: { 1: job({ page: "http://192.168.1.5/x" }) }, host: () => ({ ok: true }) });
    expect(await ask(c, "http://192.168.1.1/datei")).toBe(true);
  });
});
