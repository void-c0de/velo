// Reine Logik der Erweiterung (ohne Browser-APIs), damit sie testbar ist.

export const HOST = "com.velo.app";

/** Ist Fassung a neuer als b? */
export function isNewer(a, b) {
  const [x, y] = [a, b].map((v) => String(v || "0").split(".").map(Number));
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const d = (x[i] ?? 0) - (y[i] ?? 0);
    if (d) return d > 0;
  }
  return false;
}

export const DEFAULTS = {
  /** Downloads des Browsers an Velo uebergeben */
  takeover: true,
  /** Unbekannte Dateitypen ab dieser Groesse uebernehmen */
  minSizeMB: 20,
  /** Diese Endungen immer uebernehmen */
  exts:
    "zip rar 7z tar gz tgz bz2 xz zst iso img bin exe msi msix apk dmg deb rpm appimage " +
    "mp4 mkv avi mov wmv webm flv m4v ts mp3 flac wav m4a aac ogg opus pdf epub cbz torrent",
  /** Hosts, deren Downloads der Browser selbst macht (Komma/Leerzeichen getrennt) */
  skipHosts: "",
};

const MIME_FILE = [
  "application/octet-stream",
  "application/zip",
  "application/x-zip-compressed",
  "application/x-rar-compressed",
  "application/vnd.rar",
  "application/x-7z-compressed",
  "application/x-msdownload",
  "application/x-msi",
  "application/x-iso9660-image",
  "application/vnd.android.package-archive",
  "application/x-bittorrent",
];

/** Adresse ohne Fragment: dort steht evtl. die Kennung von Velo. */
export const bare = (url) => (url || "").split("#")[0];

export function fileNameOf(path) {
  if (!path) return null;
  const n = path.split(/[\\/]/).pop();
  return n || null;
}

/**
 * Ordner, in dem der Browser speichern wollte (auch der aus „Speichern unter“), oder null.
 * Nur aus einem vollen Pfad (Laufwerk, Netzwerkfreigabe oder `/`).
 */
export function dirOf(path) {
  const m = /^([a-z]:[\\/]|\\\\[^\\/]+\\[^\\/]+(?=\\)|\/)(?:(.*)[\\/])?[^\\/]*$/is.exec(path || "");
  return m ? m[1] + (m[2] ?? "") : null;
}

function extOf(s) {
  const last = (s || "").split(/[?#]/)[0].split(/[\\/]/).pop() || "";
  const i = last.lastIndexOf(".");
  return i > 0 ? last.slice(i + 1).toLowerCase() : "";
}

function hostOf(url) {
  try {
    return new URL(url).hostname.toLowerCase();
  } catch {
    return "";
  }
}

/**
 * Soll Velo diesen Browser-Download uebernehmen?
 * @param item  DownloadItem (url, finalUrl, filename, mime, totalBytes, byExtensionId)
 * @param s     Einstellungen (siehe DEFAULTS)
 */
export function shouldTakeOver(item, s) {
  if (!s.takeover) return false;
  const url = item.finalUrl || item.url || "";
  if (!/^(https?|ftp):/i.test(url)) return false; // blob:, data:, file:
  if (item.byExtensionId) return false;
  const host = hostOf(url);
  const skipHosts = (s.skipHosts || "").split(/[\s,;]+/).filter(Boolean);
  if (skipHosts.some((h) => host === h || host.endsWith("." + h))) return false;

  const exts = new Set((s.exts || "").toLowerCase().split(/\s+/).filter(Boolean));
  const ext = extOf(item.filename) || extOf(url);
  if (ext && exts.has(ext)) return true;
  if (item.totalBytes > 0 && item.totalBytes >= s.minSizeMB * 2 ** 20) return true;
  if (!ext && MIME_FILE.includes((item.mime || "").toLowerCase())) return true;
  return false;
}

/**
 * Von uns selbst gestarteter Download? Firefox vermerkt die Erweiterung schon beim Ereignis,
 * Chromium erst danach: dort zaehlt die zurueckgegebene Adresse, und zwar genau einmal.
 */
export function isOwnDownload(item, selfId, returned) {
  if (item.byExtensionId) return item.byExtensionId === selfId;
  return returned.delete(item.url) || returned.delete(item.finalUrl);
}

/** Name, den der Server vergibt: Content-Disposition, sonst Ende der Adresse. */
export function responseName(url, disposition) {
  const d = disposition || "";
  const decode = (v) => {
    try {
      return decodeURIComponent(v);
    } catch {
      return v;
    }
  };
  const wide = /;\s*filename\*\s*=\s*utf-8'[^']*'([^;\s]+)/i.exec(d);
  if (wide) return fileNameOf(decode(wide[1]));
  const plain = /;\s*filename\s*=\s*(?:"([^"]*)"|([^;\s]+))/i.exec(d);
  if (plain) return fileNameOf(plain[1] ?? plain[2]);
  return fileNameOf(decode(/^[a-z]+:\/\/[^/?#]+([^?#]*)/i.exec(url || "")?.[1].split("/").pop() ?? ""));
}

/**
 * Dateiname fuer Velo. Liegt die Datei schon im Ordner, meldet Firefox „film(1).zip“. Velo soll
 * sie trotzdem wiedererkennen und bekommt den Namen vom Server.
 */
export function plainName(path, serverName) {
  const name = fileNameOf(path);
  if (!name || !serverName) return name;
  for (const m of name.matchAll(/\s?\(\d+\)/g)) {
    if (name.slice(0, m.index) + name.slice(m.index + m[0].length) === serverName) return serverName;
  }
  return name;
}

/** Referer, wie ihn der Browser selbst schickt: fremde Server erfahren nur die Herkunft. */
export function refererFor(page, url) {
  try {
    const [from, to] = [new URL(page), new URL(url)];
    if (!/^https?:$/.test(from.protocol) || (from.protocol === "https:" && to.protocol !== "https:")) return null;
    return from.origin === to.origin ? from.origin + from.pathname + from.search : from.origin + "/";
  } catch {
    return null;
  }
}

/** Webadresse ohne Zugangsdaten und ohne Kennung von Velo, sonst null. */
function webPage(url) {
  try {
    const u = new URL(url);
    if (!/^https?:$/.test(u.protocol)) return null;
    u.username = u.password = "";
    if (jobToken(u.href)) u.hash = u.hash.replace(/[#&]velo-job=[0-9a-f]{32}$/, "");
    return u.href;
  } catch {
    return null;
  }
}

/**
 * Volle Adresse der Seite, auf der der Nutzer geklickt hat, oder null. Nur fuer Velo: Der
 * Dateiserver bekommt weiter nur `refererFor`. Aus privaten Fenstern geht nichts mit.
 * @param tab  Tab, in dem die Antwort ankam, oder null
 */
export function originPage(item, tab = null) {
  if (item.incognito || tab?.incognito) return null;
  const files = [item.url, item.finalUrl].map(bare);
  const [from, here] = [item.referrer, tab?.url].map(webPage).map((p) => (files.includes(bare(p)) ? null : p));
  // Oft nennt der Browser nur die Herkunft. Dann weiss der Tab mehr.
  const short = !from || from === new URL(from).origin + "/";
  return (short && here) || from;
}

export function cookieHeader(cookies) {
  return cookies.map((c) => `${c.name}=${c.value}`).join("; ");
}

/**
 * Abfrage fuer die Cookies eines Downloads. Private Fenster und Firefox-Tab-Umgebungen haben
 * eigene Cookies; ohne Angabe kaemen die des normalen Fensters.
 */
export function cookieQuery(item, url, isFirefox) {
  const storeId = item.cookieStoreId || (item.incognito ? (isFirefox ? "firefox-private" : "1") : null);
  return storeId ? { url, storeId } : { url };
}

/** Kennung des Browsers, wie Velo sie kennt. Brave gibt sich als Chrome aus. */
export function browserId(userAgent, brave = false) {
  if (brave) return "brave";
  const known = [["Firefox/", "firefox"], ["Edg/", "edge"], ["OPR/", "opera"], ["Vivaldi/", "vivaldi"], ["Chrome/", "chrome"]];
  return known.find(([mark]) => String(userAgent).includes(mark))?.[1];
}

/**
 * Header fuer gesammelte Links. Bewusst ohne Cookies: die Links koennen zu fremden
 * Seiten fuehren, Cookies der aktuellen Seite duerfen dort nicht hin.
 */
export function grabHeaders(pageUrl, userAgent) {
  const h = [];
  if (/^https?:/i.test(pageUrl || "")) h.push(["Referer", bare(pageUrl)]);
  if (userAgent) h.push(["User-Agent", userAgent]);
  return h;
}

export function uniqueUrls(list) {
  const seen = new Set();
  const out = [];
  for (const u of list) {
    if (!u || !/^(https?|ftp|magnet):/i.test(u) || seen.has(u)) continue;
    seen.add(u);
    out.push(u);
  }
  return out;
}

/**
 * Was der eine Menueeintrag tun soll. Auswahl > Link > Medien > Knopf > ganze Seite.
 * @param target  rechts angeklicktes Element ("button", "link" oder null)
 */
export function menuAction(info, target = null) {
  if ((info.selectionText || "").trim()) return "selection";
  if (info.linkUrl) return isRealLink(info.linkUrl, info.frameUrl || info.pageUrl) ? "link" : "click";
  if (info.srcUrl) return "media";
  if (target) return "click";
  return "page";
}

/** Fuehrt der Link irgendwohin? `javascript:` und `#` starten nur ein Skript. */
export function isRealLink(href, page = "") {
  if (!/^(https?|ftp|magnet):/i.test(href || "")) return false;
  return !(href.includes("#") && bare(href) === bare(page));
}

// ---------- Tabs, die Velo geoeffnet hat ----------

/** Kennung aus der Adresse (`#velo-job=…`) oder null. */
export function jobToken(url) {
  return /#(?:.*&)?velo-job=([0-9a-f]{32})$/.exec(url || "")?.[1] ?? null;
}

/** Seite ohne Subdomain (grob, ohne Liste der oeffentlichen Endungen). */
export function siteOf(url) {
  const h = hostOf(url);
  if (!h || /^[\d.]+$/.test(h) || h.includes(":")) return h;
  const p = h.split(".");
  const n = p.length;
  return p.slice(n >= 3 && p[n - 1].length === 2 && p[n - 2].length <= 3 ? -3 : -2).join(".");
}

/**
 * Darf der Browser selbst laden, wenn Velo ablehnt? Nicht bei fehlendem VPN: dann ginge der
 * Download ungeschuetzt ueber die normale Leitung.
 */
export function mayGiveBack(reply) {
  return !reply.ok && !reply.blocked;
}

/**
 * Ist in Velo ein VPN gewaehlt? Fuer den Fall, dass der Host selbst nicht mehr antwortet.
 * @param known  bisheriger Stand (undefined: unbekannt)
 */
export function vpnAfter(known, cmd, reply) {
  if (typeof reply.vpn === "boolean") return reply.vpn;
  if (reply.blocked) return true;
  // Velo nicht erreichbar und der Host sperrt trotzdem nicht: es ist keins gewaehlt
  if (cmd === "ping" && !reply.ok) return false;
  return known;
}

/** Macht der Browser aus dieser Antwort einen Download, statt sie anzuzeigen? */
export function opensAsDownload(status, type, disposition) {
  if (status < 200 || status > 299) return false;
  if (/^\s*attachment/i.test(disposition || "")) return true;
  const t = (type || "").split(";")[0].trim().toLowerCase();
  return /^[\w.+-]+\/[\w.+-]+$/.test(t) && !/^(text|image|audio|video|multipart)\/|\/(pdf|json|javascript|x-javascript|ecmascript|xml)$|\+(xml|json)$/.test(t);
}

/**
 * Ziel im Heimnetz oder auf diesem Rechner? Seiten duerfen die Erweiterung nicht dorthin schicken.
 * `new URL` rechnet Schreibweisen wie `http://3232235777/` schon in Zahlengruppen um.
 */
export function isPrivateHost(url) {
  const h = hostOf(url);
  if (h.startsWith("[")) return /^\[(::|f[cd]|fe[89ab])/.test(h); // dazu gehoeren ::1 und ::ffff:…
  const ip = /^(\d+)\.(\d+)\.\d+\.\d+$/.exec(h);
  if (!ip) return !h.includes(".") || /\.(localhost|local)$/.test(h);
  const [a, b] = [Number(ip[1]), Number(ip[2])];
  return a === 0 || a === 10 || a === 127 || (a === 100 && b >= 64 && b < 128) || (a === 169 && b === 254) || (a === 172 && b >= 16 && b < 32) || (a === 192 && b === 168);
}

/** Antwort eines Servers: Datei zum Herunterladen oder nur eine Webseite? */
export function isFileResponse(type, disposition) {
  if (/^\s*attachment/i.test(disposition || "")) return true;
  const t = (type || "").toLowerCase();
  return /^(application|audio|video)\//.test(t) && !/json|javascript|xml|xhtml/.test(t);
}

/** So lange nach einem Klick gehoert ein Download ohne Referer noch dazu. */
export const CLICK_WINDOW = 30_000;

/**
 * Zu welchem erwarteten Download gehoert dieser Browser-Download?
 * Firefox liefert im Referer die ganze Adresse samt Kennung, damit ist es eindeutig. Sonst zaehlt
 * der Tab, in dem die Antwort ankam. Nur wenn der unbekannt ist, entscheiden Seite und Klick.
 * @param jobs  [{ key, token, sites: string[], page, clickedAt, done }]
 * @param keys  Auftraege, die zum Tab des Downloads gehoeren koennen, oder null (Tab unbekannt)
 */
export function matchJob(item, jobs, now, keys = null) {
  const url = item.finalUrl || item.url || "";
  if (!/^https?:/i.test(url) || item.byExtensionId) return null;
  if (/^text\/html/i.test(item.mime || "")) return null;
  const token = jobToken(item.referrer);
  if (token) {
    const own = jobs.find((j) => j.token === token);
    if (own) return own;
    jobs = jobs.filter((j) => !j.token); // dieser Auftrag ist erledigt, die anderen sind es nicht
  }
  if (keys) return keys.map((k) => jobs.find((j) => j.key === k)).find(Boolean) ?? null;
  const from = siteOf(item.referrer);
  const page = bare(item.referrer);
  const here = (j) => Number(!!page && j.page === page);
  // Noch nichts geklickt (Captcha): andere Downloads derselben Seite hat der Nutzer gestartet
  const hits = jobs.filter((j) => (j.clickedAt || here(j)) && (j.sites.includes(from || siteOf(url)) || j.sites.includes(siteOf(url))));
  if (hits.length) return hits.sort((a, b) => here(b) - here(a) || b.clickedAt - a.clickedAt)[0];
  if (from) return null; // kommt nachweislich von einer anderen Seite
  // Nur der Rechtsklick des Nutzers: Auftraegen von Velo wird nichts auf Verdacht zugeschlagen
  const recent = jobs.filter((j) => !j.done && !j.token && now - j.clickedAt < CLICK_WINDOW);
  return recent.length === 1 ? recent[0] : null;
}

/**
 * Auftrag, dessen Seite die Datei selbst gebaut hat (blob:, data:). Velo kann so etwas nicht
 * laden, der Browser speichert es. Ohne Zuordnung wuerde der Knopf immer weiter geklickt.
 */
export function matchLocal(item, jobs, now) {
  const url = item.url || "";
  if (!/^(blob|data):/i.test(url)) return null;
  const from = siteOf(url.replace(/^blob:/i, "")) || siteOf(item.referrer);
  const hits = jobs.filter((j) => j.token && !j.done && j.clickedAt && (from ? j.sites.includes(from) : now - j.clickedAt < CLICK_WINDOW));
  return hits.length === 1 ? hits[0] : null;
}

/** Text des Menueeintrags passend zu dem, worauf rechtsgeklickt wurde (Firefox: onShown). */
export function menuTitle(contexts) {
  const c = new Set(contexts);
  if (c.has("selection")) return "Markierte Links mit Velo laden";
  if (c.has("link")) return "Link mit Velo laden";
  if (c.has("video")) return "Video mit Velo laden";
  if (c.has("audio")) return "Audio mit Velo laden";
  if (c.has("image")) return "Bild mit Velo laden";
  return "Downloads dieser Seite finden";
}
