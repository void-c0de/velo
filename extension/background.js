// Velo-Erweiterung: Kontextmenue, Auswahl/Seite an Velo, Download-Uebernahme.
// Laeuft in Chrome/Edge/Brave/Opera (Service Worker) und Firefox (Hintergrundskript).

import { DEFAULTS, HOST, bare, browserId, cookieHeader, cookieQuery, dirOf, fileNameOf, grabHeaders, isFileResponse, isNewer, isOwnDownload, isPrivateHost, jobToken, matchJob, matchLocal, mayGiveBack, menuAction, menuTitle, opensAsDownload, originPage, plainName, refererFor, responseName, shouldTakeOver, siteOf, uniqueUrls, vpnAfter } from "./lib.js";
import { tr, trm } from "./i18n.js";

const api = globalThis.browser ?? globalThis.chrome;

async function settings() {
  const s = await api.storage.local.get(DEFAULTS);
  return { ...DEFAULTS, ...s };
}

/** Der Host wartet bis 30 s auf Velo und startet es vorher evtl. (bis 20 s). Danach haengt er selbst. */
const hostLimit = (cmd) => (cmd === "ping" || cmd === "job" ? 40_000 : 75_000);

async function send(msg) {
  let timer;
  try {
    const late = new Promise((_, no) => {
      timer = setTimeout(() => no(new Error(tr("Velo-Host antwortet nicht"))), hostLimit(msg.cmd));
    });
    const r = await Promise.race([api.runtime.sendNativeMessage(HOST, msg), late]);
    if (!r) throw new Error(tr("Keine Antwort"));
    if (r.unsure) return await hostGone(r.error);
    await rememberVpn(msg.cmd, r);
    return r;
  } catch (e) {
    return hostGone(hostError(e));
  } finally {
    clearTimeout(timer);
  }
}

async function rememberVpn(cmd, reply) {
  const { vpn } = await api.storage.local.get("vpn").catch(() => ({}));
  const now = vpnAfter(vpn, cmd, reply);
  if (now !== vpn) await api.storage.local.set({ vpn: now }).catch(() => {});
}

/** Der Host fehlt oder weiss nicht, ob ein VPN gewaehlt ist: dann gilt der letzte bekannte Stand. */
async function hostGone(error) {
  const { vpn } = await api.storage.local.get("vpn").catch(() => ({}));
  if (!vpn) return { ok: false, error };
  return { ok: false, blocked: true, gone: true, error: tr("In Velo ist ein VPN gewählt, aber Velo ist nicht erreichbar. Der Browser lädt deshalb nicht. ({error})", { error }) };
}

let checking = null;

/**
 * Darf der Browser gerade selbst laden? Nur `blocked` zaehlt. Velo kennt die leere Kennung nicht
 * und antwortet sonst mit einem gewoehnlichen Fehler.
 * @param token  Auftrag, den Velo bei einer Sperre wieder anstellen soll
 */
function vpnCheck(token = "") {
  if (token) return report(token, "clicked");
  checking ??= send({ cmd: "job", token: "", event: "clicked" }).finally(() => {
    checking = null;
  });
  return checking;
}

function hostError(e) {
  const m = String(e?.message ?? e);
  if (/not found|nicht gefunden|No such native application/i.test(m)) {
    return tr("Velo-Host nicht registriert. Bitte die Einrichtung in Velo ausführen.");
  }
  return m;
}

async function flash(tabId, r) {
  const text = r.ok ? "✓" : r.blocked ? "VPN" : "!";
  const color = r.ok ? "#5dd39e" : "#ff6b81";
  try {
    await api.action.setBadgeBackgroundColor({ color, tabId });
    await api.action.setBadgeText({ text, tabId });
    await api.action.setTitle({ title: r.ok ? `Velo: ${r.info ? trm(r.info) : tr("übernommen")}` : `Velo: ${trm(r.error)}`, tabId });
    setTimeout(() => api.action.setBadgeText({ text: "", tabId }).catch(() => {}), r.ok ? 2500 : r.blocked ? 20_000 : 8000);
  } catch {
    // Tab evtl. schon zu
  }
}

async function flashActive(r) {
  const [tab] = await api.tabs.query({ active: true, currentWindow: true }).catch(() => []);
  flash(tab?.id, r);
}

// ---------- Kontextmenue ----------

// Ein einziger Eintrag: Firefox und Chrome packen mehrere Eintraege einer Erweiterung in ein
// Untermenue. Mit einem steht "Mit Velo laden" direkt im Hauptmenue.
const isFirefox = typeof globalThis.browser !== "undefined" && !!globalThis.browser.runtime?.getBrowserInfo;
const MENU = "velo";

function createMenus() {
  api.contextMenus.removeAll(() => {
    const opts = {
      id: MENU,
      title: tr("Mit Velo laden"),
      contexts: ["selection", "link", "image", "video", "audio", "page", "frame"],
    };
    // Symbol neben dem Eintrag kann nur Firefox (Chrome zeigt automatisch das Erweiterungs-Symbol)
    if (isFirefox) opts.icons = { 16: "icons/32.png", 32: "icons/32.png" };
    api.contextMenus.create(opts);
  });
}
api.runtime.onInstalled.addListener(createMenus);
api.runtime.onStartup?.addListener(createMenus);

/** Absender für Velo: So weiß es, dass die Erweiterung eingerichtet ist. */
const client = () => ({ browser: browserId(navigator.userAgent, !!navigator.brave), version: api.runtime.getManifest?.().version });

/** Meldet sich einmal bei Velo. Die Antwort ist egal, sie ändert auch den VPN-Stand nicht. */
const greet = () => void api.runtime.sendNativeMessage(HOST, { cmd: "ping", from: client() }).catch(() => {});
api.runtime.onInstalled.addListener(greet);
api.runtime.onStartup?.addListener(greet);

// Firefox: Text kurz vor dem Anzeigen anpassen ("Markierte Links …", "Link …", "Video …")
if (isFirefox && api.menus?.onShown) {
  api.menus.onShown.addListener((info) => {
    api.menus.update(MENU, { title: tr(menuTitle(info.contexts)) });
    api.menus.refresh();
  });
}

api.contextMenus.onClicked.addListener(async (info, tab) => {
  if (info.menuItemId !== MENU) return;
  const page = info.frameUrl || info.pageUrl || tab?.url || "";
  const headers = grabHeaders(page, navigator.userAgent);
  // Ein einzelner Link: fremde Server erfahren wie beim Browser nur die Herkunft
  const headersFor = (url) => grabHeaders(refererFor(page, url), navigator.userAgent);
  let r;
  switch (menuAction(info, await targetKind(tab, info))) {
    case "click":
      r = await clickTarget(tab, info, page);
      break;
    case "selection":
      r = await grabSelection(tab, info, headers);
      break;
    case "link":
      r = await send({ cmd: "grab", text: info.linkUrl, page, headers: headersFor(info.linkUrl) });
      break;
    case "media":
      r = await send({ cmd: "grab", text: info.srcUrl, page, headers: headersFor(info.srcUrl) });
      break;
    default:
      r = await grabPage(tab, headers);
  }
  flash(tab?.id, r);
});

/** Das rechts angeklickte Element (von content.js gemerkt): Knopf oder nichts. */
async function targetKind(tab, info) {
  try {
    const [res] = await api.scripting.executeScript({
      target: { tabId: tab.id, frameIds: [info.frameId ?? 0] },
      func: () => !!globalThis.__veloTarget?.closest?.("button, [role='button'], input[type='submit'], input[type='button'], [onclick]"),
    });
    return res?.result ? "button" : null;
  } catch {
    return null;
  }
}

/** Klickt fuer den Nutzer und gibt den naechsten Download dieser Seite an Velo. */
async function clickTarget(tab, info, page) {
  // Der Klick laedt schon im Browser, deshalb vorher fragen
  const free = await vpnCheck();
  if (free.blocked) return free;
  const key = `click:${tab.id}`;
  await editJobs((jobs) => {
    jobs[key] = { key, token: null, sites: [siteOf(page)], clickedAt: Date.now(), until: Date.now() + 120_000 };
  });
  try {
    const [res] = await api.scripting.executeScript({
      target: { tabId: tab.id, frameIds: [info.frameId ?? 0] },
      func: () => {
        const n = globalThis.__veloTarget;
        const b = n?.closest?.("a, button, [role='button'], input, [onclick]") ?? n;
        b?.click();
        return !!b;
      },
    });
    if (!res?.result) throw new Error(tr("Seite bitte einmal neu laden"));
    return { ok: true, info: tr("wartet auf den Download") };
  } catch (e) {
    await editJobs((jobs) => delete jobs[key]);
    return { ok: false, error: tr("Klick nicht möglich: {error}", { error: e?.message ?? e }) };
  }
}

/** Markierter Bereich als HTML (mit Links), aus allen Frames. */
function selectionInPage() {
  const sel = getSelection();
  if (!sel || sel.rangeCount === 0 || sel.isCollapsed) return null;
  const div = document.createElement("div");
  for (let i = 0; i < sel.rangeCount; i++) div.appendChild(sel.getRangeAt(i).cloneContents());
  // Links absolut machen (relative Adressen kennt nur die Seite selbst)
  for (const a of div.querySelectorAll("a[href]")) a.setAttribute("href", new URL(a.getAttribute("href"), document.baseURI).href);
  for (const el of div.querySelectorAll("[src]")) el.setAttribute("src", new URL(el.getAttribute("src"), document.baseURI).href);
  // Ein Link, in dem die Auswahl nur beginnt, steckt nicht im Fragment: Vorfahren pruefen
  const extra = [];
  for (let i = 0; i < sel.rangeCount; i++) {
    const a = sel.getRangeAt(i).commonAncestorContainer;
    const link = (a.nodeType === 1 ? a : a.parentElement)?.closest?.("a[href]");
    if (link) extra.push(link.href);
  }
  return { html: div.innerHTML, text: sel.toString() + "\n" + extra.join("\n"), base: document.baseURI };
}

async function grabSelection(tab, info, headers) {
  let parts = [];
  try {
    const res = await api.scripting.executeScript({ target: { tabId: tab.id, allFrames: true }, func: selectionInPage });
    parts = res.map((r) => r.result).filter(Boolean);
  } catch {
    // z. B. Browser-interne Seiten: nur der reine Text aus dem Menue
  }
  if (parts.length === 0) {
    return send({ cmd: "grab", text: info.selectionText || "", page: info.pageUrl, headers });
  }
  return send({
    cmd: "grab",
    html: parts.map((p) => p.html).join("\n"),
    text: parts.map((p) => p.text).join("\n"),
    page: parts[0].base,
    headers,
  });
}

/** Links, Videos und Audios der Seite (alle Frames). Eingebettete Bilder sind meist nur Deko. */
function linksInPage() {
  const out = [];
  for (const a of document.querySelectorAll("a[href]")) out.push(a.href);
  for (const el of document.querySelectorAll("video[src], audio[src], source[src], track[src]")) out.push(el.src);
  return out;
}

async function grabPage(tab, headers) {
  try {
    const res = await api.scripting.executeScript({ target: { tabId: tab.id, allFrames: true }, func: linksInPage });
    const urls = uniqueUrls(res.flatMap((r) => r.result ?? []));
    if (urls.length === 0) return { ok: false, error: tr("Keine Links auf dieser Seite") };
    return send({ cmd: "grab", text: urls.join("\n"), page: tab.url, headers });
  } catch (e) {
    return { ok: false, error: tr("Seite nicht lesbar: {error}", { error: e?.message ?? e }) };
  }
}

// ---------- Tabs, die Velo geoeffnet hat ----------

// Auftraege liegen im Sitzungsspeicher: der Browser darf dieses Skript jederzeit beenden.
// key: Tab-Nummer oder "click:<Tab>"; token: Kennung von Velo (null = Rechtsklick)
let jobLock = Promise.resolve();

async function readJobs() {
  const { jobs = {} } = await api.storage.session.get("jobs");
  const now = Date.now();
  return Object.fromEntries(Object.entries(jobs).filter(([, j]) => j.until > now));
}

/** Aenderungen am Sitzungsspeicher nacheinander, damit keine verloren geht. */
function locked(step) {
  const run = jobLock.then(step);
  jobLock = run.catch(() => {});
  return run;
}

function editJobs(change) {
  return locked(async () => {
    const jobs = await readJobs();
    const out = change(jobs);
    await api.storage.session.set({ jobs });
    return out;
  });
}

/** Tabs, die aus einem Auftrags-Tab heraus aufgingen: Tab -> Ursprung. */
async function readKids() {
  const { kids = {} } = await api.storage.session.get("kids");
  return kids;
}

/** Auftraege, zu denen ein Tab gehoeren kann. */
async function keysOf(tabId) {
  const kids = await readKids();
  // Der Auftrag kann auch in den neuen Tab gewandert sein, waehrend der alte noch laedt
  const opened = Object.keys(kids).filter((id) => kids[id] === tabId);
  return [tabId, kids[tabId], ...opened].filter((id) => id !== undefined).flatMap((id) => [String(id), `click:${id}`]);
}

async function report(token, event) {
  return token ? send({ cmd: "job", token, event }) : { ok: true };
}

/**
 * Meldungen eines Tabs nacheinander. Jede laeuft ueber einen eigenen Host-Prozess: gleichzeitig
 * geschickt koennte "working" erst nach "captcha" bei Velo ankommen.
 */
const queues = new Map();
function inOrder(tabId, step) {
  const run = (queues.get(tabId) ?? Promise.resolve()).then(step);
  const done = run.catch(() => {}).then(() => {
    if (queues.get(tabId) === done) queues.delete(tabId);
  });
  queues.set(tabId, done);
  return run;
}

const claiming = new Set();

/** Jede Kennung nur einmal anfragen, auch wenn der Browser dieses Skript zwischendurch beendet. */
function firstAsk(token) {
  if (claiming.has(token)) return false;
  claiming.add(token);
  return locked(async () => {
    const { asked = [] } = await api.storage.session.get("asked");
    if (asked.includes(token)) return false;
    await api.storage.session.set({ asked: [...asked, token].slice(-500) });
    return true;
  });
}

const claims = new Map(); // Tab -> { busy, fails: [Zeitpunkt] }

/** Jede Anfrage startet einen Host-Prozess: je Tab nur eine zur Zeit und wenige falsche pro Minute. */
function startClaim(tabId) {
  const c = claims.get(tabId) ?? { busy: false, fails: [] };
  claims.set(tabId, c);
  c.fails = c.fails.filter((t) => Date.now() - t < 60_000);
  if (c.busy || c.fails.length >= 3) return null;
  c.busy = true;
  return (ok) => {
    c.busy = false;
    if (!ok) c.fails.push(Date.now());
  };
}

/** Tab frisch von aussen geoeffnet, wie Velo es tut? Links auf Seiten hinterlassen Verlauf oder Referer. */
async function isFreshTab(tab) {
  if (tab.openerTabId !== undefined) return false;
  const func = () => history.length <= 1 && !document.referrer;
  const [res] = await api.scripting.executeScript({ target: { tabId: tab.id }, func }).catch(() => []);
  return !!res?.result;
}

api.tabs.onUpdated.addListener(onTabChange);

// Browser wurde gerade erst gestartet: Tab kann vor der Erweiterung fertig gewesen sein
api.tabs.query({}).then((tabs) => {
  for (const t of tabs) if (jobToken(t.url)) onTabChange(t.id, { url: t.url }, t);
});

async function onTabChange(tabId, change, tab) {
  const token = jobToken(change.url ?? tab.url);
  const jobs = await readJobs();
  const claimed = token && jobs[tabId]?.token !== token && !claiming.has(token) && startClaim(tabId);
  const unasked = claimed && (await firstAsk(token));
  if (claimed && !unasked) claimed(true);
  if (unasked) {
    // Nur Velo weiss, ob die Kennung echt ist: fremde Seiten koennen nichts ausloesen
    const r = await report(token, "claim");
    claimed(r.ok);
    // Die Sperre gilt vor der Kennung: sie kann erfunden sein
    if (r.blocked && (await isFreshTab({ ...tab, id: tabId }))) closeJobTab(tabId, true);
    if (r.ok) {
      await editJobs((all) => {
        all[tabId] = { key: String(tabId), token, sites: [siteOf(tab.url)], page: bare(tab.url), clickedAt: 0, until: Date.now() + 20 * 60_000 };
      });
      const now = await api.tabs.get(tabId).catch(() => null);
      if (now?.status === "complete") runResolver(tabId);
    }
    return;
  }
  if (!jobs[tabId]?.token || jobs[tabId].done) return;
  const site = siteOf(tab.url);
  if (change.url) {
    await editJobs((all) => {
      const job = all[tabId];
      if (!job) return;
      job.page = bare(change.url);
      // Weiterleitungen gehoeren dazu. Nach einem Klick kann es Werbung sein.
      if (site && !job.clickedAt && !job.sites.includes(site)) job.sites.push(site);
    });
  }
  if (change.status !== "complete") return;
  const { own, first } = await editJobs((all) => {
    const job = all[tabId];
    if (!job) return {};
    const [own, first] = [job.sites.includes(site), !job.away];
    job.away = !own;
    return { own, first };
  });
  if (own) runResolver(tabId);
  else if (first) inOrder(tabId, () => onJobEvent(tabId, "stuck")); // fremde Seite: der Nutzer entscheidet
}

function runResolver(tabId) {
  // Laeuft im Kontext der Seite, deshalb getrennt
  api.scripting.executeScript({ target: { tabId }, files: ["opener.js"], world: "MAIN" }).catch(() => {});
  api.scripting.executeScript({ target: { tabId }, files: ["resolver.js"] }).catch(() => {});
}

// Werbe-Tabs, die unser Klick geoeffnet hat, wieder schliessen. Gleiche Seite: dort weitermachen.
api.tabs.onCreated.addListener(async (tab) => {
  const jobs = await readJobs();
  const job = jobs[tab.openerTabId];
  if (job || jobs[`click:${tab.openerTabId}`]) {
    await locked(async () => {
      const kids = Object.entries(await readKids()).slice(-50);
      await api.storage.session.set({ kids: { ...Object.fromEntries(kids), [tab.id]: tab.openerTabId } });
    });
  }
  if (!job?.token || Date.now() - job.clickedAt > 3000) return;
  setTimeout(async () => {
    const t = await api.tabs.get(tab.id).catch(() => null);
    if (!t) return;
    if (job.sites.includes(siteOf(t.url))) {
      const moved = await editJobs((all) => {
        if (!all[job.key] || all[job.key].done) return false;
        all[tab.id] = { ...all[job.key], key: String(tab.id), page: bare(t.url) };
        delete all[job.key];
        return true;
      });
      if (moved && t.status === "complete") runResolver(tab.id);
    } else {
      api.tabs.remove(tab.id).catch(() => {});
    }
  }, 4000);
});

api.tabs.onRemoved.addListener(async (tabId) => {
  const token = await editJobs((jobs) => {
    const job = jobs[tabId];
    delete jobs[tabId];
    return job?.done ? null : job?.token; // Download ist schon unterwegs zu Velo: kein Abbruch
  });
  if (token) inOrder(tabId, () => report(token, "closed"));
});

/** Pop-up auf eine fremde Seite: Datei oder Werbung? Nur die Kopfzeilen zaehlen. */
async function isFileUrl(tabId, url) {
  const job = (await readJobs())[tabId];
  if (!job?.token || job.done || !/^https?:/i.test(url)) return false;
  if (isPrivateHost(url) && !isPrivateHost(job.page)) return false;
  // Auch die Nachfrage geht ueber die Leitung des Browsers
  const free = await vpnCheck(job.token);
  if (free.blocked) dropJobTab(tabId);
  if (!free.ok) return false;
  const stop = new AbortController();
  const timer = setTimeout(() => stop.abort(), 10_000);
  const isFile = async (method) => {
    const r = await fetch(url, { method, signal: stop.signal, credentials: "omit" });
    return r.ok && isFileResponse(r.headers.get("content-type"), r.headers.get("content-disposition"));
  };
  try {
    // HEAD verbraucht keine Einmal-Links, kann aber nicht jeder Server
    return (await isFile("HEAD").catch(() => false)) || (await isFile("GET"));
  } catch {
    return false;
  } finally {
    clearTimeout(timer);
    stop.abort();
  }
}

/** Meldung aus resolver.js */
async function onJobEvent(tabId, event) {
  const job = (await readJobs())[tabId];
  // Kein offener Auftrag mehr: ein weiterer Klick wuerde an Velo (und der VPN-Pruefung) vorbei laden
  if (!job?.token || job.done) return { stop: true };
  if (event === "clicked") {
    const r = await report(job.token, event);
    if (r.blocked) return dropJobTab(tabId);
    const open = await editJobs((jobs) => {
      if (!jobs[tabId] || jobs[tabId].done) return false;
      jobs[tabId].clickedAt = Date.now();
      return true;
    });
    return { stop: !open };
  }
  if (!["working", "captcha", "stuck"].includes(event)) return;
  if (event !== "working") {
    const tab = await api.tabs.update(tabId, { active: true }).catch(() => null);
    if (tab) api.windows?.update(tab.windowId, { focused: true }).catch(() => {});
  }
  if ((await report(job.token, event)).blocked) return dropJobTab(tabId);
}

/** VPN fehlt: Seite schliessen. Velo oeffnet sie neu, sobald es wieder da ist. */
async function dropJobTab(tabId) {
  await editJobs((jobs) => delete jobs[tabId]);
  closeJobTab(tabId, true);
  return { stop: true };
}

/** @param blocked  VPN fehlt: die Seite darf auch im letzten Tab nicht weiterlaufen */
async function closeJobTab(tabId, blocked = false) {
  const tab = await api.tabs.get(tabId).catch(() => null);
  if (!tab) return;
  api.tabs.sendMessage(tabId, "velo-stop").catch(() => {});
  // Letzter Tab im Fenster: nicht schliessen, sonst beendet sich der Browser
  const all = await api.tabs.query({ windowId: tab.windowId });
  if (all.length > 1) api.tabs.remove(tabId).catch(() => {});
  else if (blocked) api.tabs.update(tabId, { url: "about:blank" }).catch(() => {});
}

// ---------- Antworten der Server ----------

// Vor jedem Download kommt seine Antwort hier vorbei: daher sind Tab, Methode und Name bekannt.
api.webRequest.onHeadersReceived.addListener(
  onHeaders,
  { urls: ["http://*/*", "https://*/*"], types: ["main_frame", "sub_frame"] },
  isFirefox ? ["blocking", "responseHeaders"] : ["responseHeaders"],
);

function onHeaders(d) {
  const header = (name) => d.responseHeaders?.find((h) => h.name.toLowerCase() === name)?.value;
  const [type, disposition] = [header("content-type"), header("content-disposition")];
  const file = opensAsDownload(d.statusCode, type, disposition);
  // Den Rest zeigt der Browser meistens nur an. Ob doch ein Download daraus wird, zeigt sich spaeter.
  if (!file && d.method === "GET" && (!type || /^\s*text\/html/i.test(type))) return undefined;
  const noted = noteAnswer({ url: bare(d.url), method: d.method, tabId: d.tabId, name: responseName(d.url, disposition) });
  return file && isFirefox ? holdAnswer(d.tabId, noted) : undefined;
}

/** Firefox: Die Datei kommt erst, wenn Velo zugestimmt hat. Kleine waeren sonst sofort fertig. */
async function holdAnswer(tabId, noted) {
  const [keys, jobs] = await Promise.all([keysOf(tabId), readJobs(), noted]);
  const job = keys.map((k) => jobs[k]).find(Boolean);
  const r = await vpnCheck(job && !job.done ? job.token ?? "" : "");
  if (!r.blocked) return {};
  if (job?.token) dropJobTab(Number(job.key));
  flashActive(r);
  return { cancel: true };
}

// Im Sitzungsspeicher, denn der Dialog „Speichern unter“ kann lange offen stehen
function noteAnswer(answer) {
  return locked(async () => {
    const { answers = [] } = await api.storage.session.get("answers");
    await api.storage.session.set({ answers: [...answers, answer].slice(-50) });
  }).catch(() => {});
}

/** Antwort, aus der dieser Download entstand. Jede gilt nur fuer einen. */
function takeAnswer(item) {
  const urls = [item.finalUrl, item.url].filter(Boolean).map(bare);
  return locked(async () => {
    const { answers = [] } = await api.storage.session.get("answers");
    const i = answers.findLastIndex((a) => urls.includes(a.url));
    if (i < 0) return null;
    const [hit] = answers.splice(i, 1);
    await api.storage.session.set({ answers });
    return hit;
  }).catch(() => null);
}

// ---------- Download-Uebernahme ----------

/** Laufende Uebergaben. Ein Update der Erweiterung wartet auf sie. */
let handing = 0;
function handover(step) {
  return async (item) => {
    handing++;
    try {
      return await step(item);
    } finally {
      handing--;
    }
  };
}

/** Adressen, die wir selbst an Chromium zurueckgeben (siehe isOwnDownload) */
const returned = new Set();
/** Von uns fortgesetzte Downloads: gerade erst geprueft */
const approved = new Set();

const isNetwork = (item) => /^(https?|ftp):/i.test(item.finalUrl || item.url || "");
const stateOf = async (id) => (await api.downloads.search({ id }).catch(() => []))[0]?.state;

function resume(id) {
  approved.add(id);
  return api.downloads.resume(id).catch(() => approved.delete(id));
}

/** Download samt Datei und Eintrag verwerfen. */
async function discard(id) {
  await api.downloads.cancel(id).catch(() => {});
  if ((await stateOf(id)) === "complete") await api.downloads.removeFile(id).catch(() => {});
  await api.downloads.erase({ id }).catch(() => {});
}

/** Kleine Datei: wartet kurz, bis sie fertig ist. */
async function letFinish(id) {
  for (const end = Date.now() + 2000; Date.now() < end; await new Promise((r) => setTimeout(r, 100))) {
    const [now] = await api.downloads.search({ id }).catch(() => []);
    if (now?.state !== "in_progress" || now.totalBytes > 2 ** 20) return;
  }
}

/**
 * Nimmt dem Browser den Download ab, bevor Velo gefragt wird.
 * - "held": Chromium haelt nur an und kann genau diesen Download fortsetzen
 * - "gone": Firefox bricht ab, denn sein Platzhalter belegt sonst den Dateinamen
 * - "complete": schon fertig (kleine Datei). Sie bleibt liegen, bis Velo zugesagt hat:
 *   Einmal-Links laden kein zweites Mal.
 * - null: nichts zu uebernehmen
 */
async function takeFromBrowser(id, held, hasJob) {
  if (held) return "held";
  // Ein Abbruch ist in Firefox endgueltig: Einmal-Links kleiner Dateien waeren danach verloren
  if (hasJob && isFirefox) await letFinish(id);
  const stopped = await api.downloads.cancel(id).then(() => true, () => false);
  if ((await stateOf(id)) === "complete") return "complete";
  if (!stopped && !hasJob) return null; // schon abgebrochen
  await api.downloads.erase({ id }).catch(() => {});
  return "gone";
}

/**
 * „Ersetzen“ in Firefox: Beim Abbrechen loescht er die alte Datei. Velo bringt sie vorher in
 * Sicherheit. `true` heisst: Dort lag eine Datei, genau sie soll ersetzt werden.
 */
async function keepOld(path, since) {
  let timer;
  const late = new Promise((done) => (timer = setTimeout(done, 5000)));
  const r = await Promise.race([api.runtime.sendNativeMessage(HOST, { cmd: "keep", path, since }), late]).catch(() => null);
  clearTimeout(timer);
  return !!r?.ok;
}

/** Chromium legt den Ordner erst kurz nach dem Anlegen fest, auch wenn der Download schon haelt. */
async function folderOf(item) {
  for (const end = Date.now() + 1000; !isFirefox && !dirOf(item.filename) && Date.now() < end; await new Promise((r) => setTimeout(r, 50))) {
    const [now] = await api.downloads.search({ id: item.id }).catch(() => []);
    if (now?.state !== "in_progress") break;
    if (dirOf(now.filename)) return dirOf(now.filename);
  }
  return dirOf(item.filename);
}

/** Der Browser speichert selbst: Auftrag beenden. Die Seite bleibt offen, sie liefert evtl. noch. */
async function endJob(job) {
  await editJobs((jobs) => delete jobs[job.key]);
  if (!job.token) return;
  api.tabs.sendMessage(Number(job.key), "velo-stop").catch(() => {});
  if (!job.done) inOrder(Number(job.key), () => report(job.token, "closed"));
}

/** Diesen Download laedt der Browser selbst, aber nur, wenn kein gewaehltes VPN fehlt. */
async function leaveToBrowser(item, job, held) {
  const r = await vpnCheck(job && !job.done ? job.token ?? "" : "");
  if (r.blocked) {
    await discard(item.id);
    if (job?.token) dropJobTab(Number(job.key));
    return flashActive(r);
  }
  if (held) await resume(item.id);
  if (job) await endJob(job);
}

/**
 * Velo lehnt ab, Firefox hat schon abgebrochen: noch einmal laden, nichts geht verloren.
 * Liefert einen Hinweis fuer den Nutzer oder "".
 */
async function loadInBrowser(item, url) {
  if (!isFirefox) {
    returned.add(url);
    setTimeout(() => returned.delete(url), 60_000);
  }
  const opts = { url };
  if (isFirefox) {
    const referer = refererFor(item.referrer, url);
    if (referer) opts.headers = [{ name: "Referer", value: referer }];
    if (item.incognito) opts.incognito = true;
    else if (item.cookieStoreId) opts.cookieStoreId = item.cookieStoreId;
  }
  // Firefox vergaebe sonst einen Namen aus der Adresse statt des richtigen
  const filename = fileNameOf(item.filename);
  try {
    const id = await api.downloads.download(filename ? { ...opts, filename } : opts).catch((e) => {
      // Dialog „Speichern unter“ abgebrochen: nicht noch einmal fragen
      if (!filename || /cancell?ed/i.test(e?.message ?? "")) throw e;
      // Nur der Name kann stoeren. Privates Fenster und Anmeldung bleiben.
      return api.downloads.download(opts);
    });
    // Den Ordner aus „Speichern unter“ darf eine Erweiterung nicht vorgeben
    const [now] = await api.downloads.search({ id }).catch(() => []);
    const [wanted, dir] = [dirOf(item.filename), dirOf(now?.filename)];
    return wanted && dir && wanted !== dir ? ` ${tr("Der Browser speichert in {dir}.", { dir })}` : "";
  } catch (e) {
    return /cancell?ed/i.test(e?.message ?? "") ? "" : ` ${tr("Auch der Browser kann nicht laden: {error}", { error: e?.message ?? e })}`;
  }
}

api.downloads.onCreated.addListener(handover(async (item) => {
  if (isOwnDownload(item, api.runtime.id, returned)) return;
  if (!isNetwork(item)) {
    const job = matchLocal(item, Object.values(await readJobs()), Date.now());
    if (job) await endJob(job);
    return;
  }
  // Zuerst anhalten. Firefox bricht beim Pausieren die Verbindung ab, dort wartet schon die Antwort (holdAnswer).
  const held = !isFirefox && (await api.downloads.pause(item.id).then(() => true, () => false));
  const [s, open, answer] = await Promise.all([settings(), readJobs(), takeAnswer(item)]);
  const keys = answer?.tabId >= 0 ? await keysOf(answer.tabId) : null;
  const job = matchJob(item, Object.values(open), Date.now(), keys);
  // Ein abgeschicktes Formular kann Velo nicht wiederholen
  const form = !!answer && answer.method !== "GET";
  if (form || (!job && !shouldTakeOver(item, s))) return leaveToBrowser(item, job, held);
  const url = item.finalUrl || item.url;
  // Gleich fragen: Der Tab kann bald zu oder woanders sein
  const tab = answer?.tabId >= 0 ? api.tabs.get(answer.tabId).catch(() => null) : null;
  // Ab jetzt kein Klick mehr: ein zweiter Download gehoerte zu keinem Auftrag und liefe im Browser
  if (job?.token) {
    api.tabs.sendMessage(Number(job.key), "velo-stop").catch(() => {});
    editJobs((jobs) => {
      if (jobs[job.key]) jobs[job.key].done = true;
    });
  }
  const filename = isFirefox ? plainName(item.filename, answer?.name) : fileNameOf(item.filename);
  // Mit „(1)“ im Namen ist Firefox der alten Datei schon ausgewichen
  const exact = isFirefox && dirOf(item.filename) && filename === fileNameOf(item.filename);
  // Schon fertig: Dann laege dort die neue Datei, nicht die alte
  const replace = exact && (await stateOf(item.id)) === "in_progress" && (await keepOld(item.filename, Date.parse(item.startTime) || Date.now()));
  const dir = await folderOf(item);
  const taken = await takeFromBrowser(item.id, held, !!job);
  if (!taken) return;
  // Schon fertig und kein Auftrag (oder selbst ersetzt): Datei behalten, wenn sie geladen werden durfte
  if (taken === "complete" && (!job || replace)) return leaveToBrowser(item, job, false);
  const headers = [];
  try {
    const c = cookieHeader(await api.cookies.getAll(cookieQuery(item, url, isFirefox)));
    if (c) headers.push(["Cookie", c]);
  } catch {
    // ohne Cookie-Recht weiter
  }
  const referer = refererFor(item.referrer, url);
  if (referer) headers.push(["Referer", referer]);
  headers.push(["User-Agent", navigator.userAgent]);

  const page = originPage(item, await tab);
  const r = await send({ cmd: "download", url, filename, dir, headers, page, job: job?.token ?? null, target: replace ? item.filename : null });
  if (job) {
    // Zuerst austragen, dann schliessen: sonst meldet das Schliessen einen Abbruch
    await editJobs((jobs) => delete jobs[job.key]);
    // Ohne VPN ebenfalls schliessen: Velo oeffnet die Seite neu, sobald es wieder da ist
    if ((r.ok || r.blocked) && job.token) closeJobTab(Number(job.key), r.blocked);
  }
  if (!mayGiveBack(r)) {
    if (taken !== "gone") await discard(item.id);
  } else if (taken === "held") {
    await resume(item.id);
  } else if (taken === "gone") {
    r.error = `${r.error ? trm(r.error) : tr("Velo hat abgelehnt.")}${await loadInBrowser(item, url)}`;
  }
  flashActive(r);
}));

/** Laufende Downloads des Browsers anhalten, wenn das gewaehlte VPN fehlt. Der geladene Teil bleibt. */
async function stopIfBlocked(query) {
  const running = (await api.downloads.search(query).catch(() => [])).filter((d) => d.state === "in_progress" && !d.paused && isNetwork(d));
  if (running.length === 0) return;
  const r = await vpnCheck();
  if (!r.blocked) return;
  await Promise.all(running.map((d) => api.downloads.pause(d.id).catch(() => discard(d.id))));
  flashActive(r);
}

// „Fortsetzen“ und „Erneut versuchen“ starten denselben Download neu, ohne ihn als neu zu melden
api.downloads.onChanged.addListener(async (d) => {
  if (d.state?.current !== "in_progress" && d.paused?.current !== false) return;
  if (approved.delete(d.id)) return;
  await stopIfBlocked({ id: d.id });
});

// Firefox setzt beim Start unfertige Downloads selbst fort: einmal je Sitzung pruefen
locked(async () => {
  const { geprueft } = await api.storage.session.get("geprueft");
  if (!geprueft) await api.storage.session.set({ geprueft: true });
  return !geprueft;
}).then((first) => first && stopIfBlocked({ state: "in_progress" }), () => {});

// ---------- Eigene Updates ----------

// Firefox holt sie selbst (update_url im Manifest). Chromium laedt einen Ordner, den Velo bei
// jedem Update erneuert: Dort genuegt es, sich neu zu laden.
const DAY = 24 * 60 * 60_000;
const pause = (ms) => new Promise((r) => setTimeout(r, ms));

/** Neuladen vergisst Auftraege und Uebergaben. */
async function idle() {
  if (handing || queues.size || Object.keys(await readJobs()).length) return false;
  return !(await api.downloads.search({ state: "in_progress" })).some((d) => !d.paused && isNetwork(d));
}

async function reloadWhenIdle(before) {
  while (!(await idle())) await pause(5000);
  await before?.();
  api.runtime.reload();
}

/** Fassung im Ordner, wenn sie neuer ist als die laufende */
async function newerInFolder() {
  const file = await fetch(api.runtime.getURL("manifest.json"), { cache: "no-store" });
  const { version } = await file.json();
  return isNewer(version, api.runtime.getManifest().version) ? version : null;
}

let updating = false;
async function updateFromFolder() {
  if (updating) return;
  updating = true;
  try {
    const version = await newerInFolder();
    const { reloaded } = await api.storage.local.get("reloaded");
    // Hat das Neuladen nicht geholfen, nicht im Kreis laufen
    if (!version || (reloaded?.version === version && Date.now() - reloaded.at < DAY)) return;
    await pause(10_000); // der Installer schreibt vielleicht noch
    if ((await newerInFolder()) !== version) return;
    await reloadWhenIdle(() => api.storage.local.set({ reloaded: { version, at: Date.now() } }));
  } catch {
    // halb geschriebene Datei: beim naechsten Mal
  } finally {
    updating = false;
  }
}

if (isFirefox) {
  // Ohne diesen Empfaenger tauscht Firefox die Erweiterung mitten in einem Auftrag aus
  api.runtime.onUpdateAvailable.addListener(async () => {
    await api.storage.session.set({ update: true }); // Firefox darf dieses Skript zwischendurch beenden
    await reloadWhenIdle();
  });
  api.storage.session.get("update").then(({ update }) => update && reloadWhenIdle()).catch(() => {});
} else {
  updateFromFolder();
  setInterval(updateFromFolder, 30 * 60_000);
}

// ---------- Popup ----------

api.runtime.onMessage.addListener((msg, sender, reply) => {
  if (msg?.type === "is-file" && sender.tab) {
    isFileUrl(sender.tab.id, String(msg.url)).then(reply);
    return true;
  }
  if (msg?.type === "job" && sender.tab) {
    inOrder(sender.tab.id, () => onJobEvent(sender.tab.id, msg.event)).then((r) => reply(r ?? {}), () => reply({}));
    return true;
  }
  // Nur aus dem Popup: Velo ist deinstalliert und kann die Sperre nicht mehr selbst aufheben
  if (msg?.type === "vpn-vergessen" && !sender.tab) {
    api.storage.local.set({ vpn: false }).then(() => reply({ ok: true }));
    return true;
  }
  if (msg?.type === "ping") {
    send({ cmd: "ping", from: client() }).then(reply);
    return true;
  }
  if (msg?.type === "grab-page") {
    grabPage(msg.tab, grabHeaders(msg.tab.url, navigator.userAgent)).then((r) => {
      flash(msg.tab.id, r);
      reply(r);
    });
    return true;
  }
  return false;
});
