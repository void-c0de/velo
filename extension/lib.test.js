import { describe, expect, it } from "vitest";
import { DEFAULTS, browserId, isNewer, cookieHeader, cookieQuery, dirOf, fileNameOf, grabHeaders, isFileResponse, isOwnDownload, isPrivateHost, isRealLink, jobToken, matchJob, matchLocal, mayGiveBack, menuAction, menuTitle, opensAsDownload, originPage, plainName, refererFor, responseName, shouldTakeOver, siteOf, uniqueUrls, vpnAfter } from "./lib.js";

const item = (o) => ({ url: "https://cdn.example.com/a.zip", finalUrl: "", filename: "", mime: "", totalBytes: 0, byExtensionId: undefined, ...o });

describe("browserId", () => {
  it("erkennt die Browser, auch die mit Chrome in der Kennung", () => {
    const chrome = "Mozilla/5.0 (Windows NT 10.0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0.0.0 Safari/537.36";
    expect(browserId("Mozilla/5.0 (Windows NT 10.0; rv:140.0) Gecko/20100101 Firefox/140.0")).toBe("firefox");
    expect(["", " Edg/140.0", " OPR/120.0", " Vivaldi/7.5"].map((s) => browserId(chrome + s))).toEqual(["chrome", "edge", "opera", "vivaldi"]);
    expect(browserId(chrome, true)).toBe("brave");
    expect(browserId("etwas anderes")).toBeUndefined();
  });
});

describe("isNewer", () => {
  it("vergleicht Zahlen, nicht Buchstaben", () => {
    const pairs = [["0.2.10", "0.2.9"], ["1.0", "0.9.9"], ["0.2.5.1", "0.2.5"], ["0.2.5", "0.2.5"], ["0.2.5", "0.2.5.0"], ["0.2.4", "0.2.5"], ["", "0.2.5"], [undefined, "0.2.5"]];
    expect(pairs.map(([a, b]) => isNewer(a, b))).toEqual([true, true, true, false, false, false, false, false]);
  });
});

describe("shouldTakeOver", () => {
  const s = { ...DEFAULTS };
  it("nimmt typische Dateien", () => {
    expect(shouldTakeOver(item({}), s)).toBe(true);
    expect(shouldTakeOver(item({ url: "https://a.de/dl?id=5", filename: "C:\\Users\\x\\Downloads\\Setup.EXE" }), s)).toBe(true);
    expect(shouldTakeOver(item({ url: "https://a.de/get/123", mime: "application/x-msdownload" }), s)).toBe(true);
  });
  it("laesst kleine/unbekannte Dateien dem Browser", () => {
    expect(shouldTakeOver(item({ url: "https://a.de/bild.png", totalBytes: 50_000 }), s)).toBe(false);
    expect(shouldTakeOver(item({ url: "https://a.de/x.html" }), s)).toBe(false);
  });
  it("grosse Datei unbekannten Typs ab Mindestgroesse", () => {
    expect(shouldTakeOver(item({ url: "https://a.de/x.dat", totalBytes: 50 * 2 ** 20 }), s)).toBe(true);
    expect(shouldTakeOver(item({ url: "https://a.de/x.dat", totalBytes: 50 * 2 ** 20 }), { ...s, minSizeMB: 100 })).toBe(false);
  });
  it("niemals: aus, blob/data, eigene Neustarts, andere Erweiterungen", () => {
    expect(shouldTakeOver(item({}), { ...s, takeover: false })).toBe(false);
    expect(shouldTakeOver(item({ url: "blob:https://a.de/123" }), s)).toBe(false);
    expect(shouldTakeOver(item({ url: "data:application/zip;base64,AAA" }), s)).toBe(false);
    expect(shouldTakeOver(item({ byExtensionId: "abc" }), s)).toBe(false);
  });
  it("Ausnahme-Hosts", () => {
    expect(shouldTakeOver(item({}), { ...s, skipHosts: "example.com" })).toBe(false);
    expect(shouldTakeOver(item({}), { ...s, skipHosts: "other.org, foo.de" })).toBe(true);
  });
});

describe("isOwnDownload", () => {
  const url = "https://cdn.example.com/a.zip";
  it("eigene Kennung zählt, fremde Erweiterungen nicht", () => {
    expect(isOwnDownload(item({ byExtensionId: "velo" }), "velo", new Set())).toBe(true);
    expect(isOwnDownload(item({ byExtensionId: "fremd" }), "velo", new Set())).toBe(false);
    expect(isOwnDownload(item({}), "velo", new Set())).toBe(false);
  });
  it("zurückgegebene Adresse gilt genau einmal, der nächste Klick wird wieder geprüft", () => {
    const back = new Set([url]);
    expect(isOwnDownload(item({}), "velo", back)).toBe(true);
    expect(isOwnDownload(item({}), "velo", back)).toBe(false);
    const viaRedirect = new Set([url]);
    expect(isOwnDownload(item({ finalUrl: "https://s3.example/x" }), "velo", viaRedirect)).toBe(true);
  });
});

describe("cookieHeader", () => {
  it("baut Cookie-Zeile", () => {
    expect(cookieHeader([{ name: "a", value: "1" }, { name: "b", value: "x y" }])).toBe("a=1; b=x y");
    expect(cookieHeader([])).toBe("");
  });
});

describe("grabHeaders", () => {
  it("nur Referer + User-Agent, nie Cookies (Links koennen zu fremden Seiten gehen)", () => {
    const h = grabHeaders("https://a.de/seite", "UA/1");
    expect(h).toEqual([["Referer", "https://a.de/seite"], ["User-Agent", "UA/1"]]);
  });
  it("keine Referer fuer interne Seiten", () => {
    expect(grabHeaders("chrome://newtab/", "UA")).toEqual([["User-Agent", "UA"]]);
  });
});

describe("uniqueUrls / fileNameOf", () => {
  it("filtert und entdoppelt", () => {
    expect(uniqueUrls(["https://a.de/1", "javascript:void(0)", "https://a.de/1", "", "mailto:x@y.z", "magnet:?xt=urn:btih:1"])).toEqual([
      "https://a.de/1",
      "magnet:?xt=urn:btih:1",
    ]);
  });
  it("Dateiname aus Browser-Pfad", () => {
    expect(fileNameOf("C:\\Users\\x\\Downloads\\a b.zip")).toBe("a b.zip");
    expect(fileNameOf("/home/x/a.zip")).toBe("a.zip");
    expect(fileNameOf("")).toBe(null);
  });
});

describe("dirOf", () => {
  it("Ordner aus dem Browser-Pfad, auch mit Umlauten und Leerzeichen", () => {
    expect(dirOf("D:\\Filme & Spiele\\Größe\\a b.zip")).toBe("D:\\Filme & Spiele\\Größe");
    expect(dirOf("D:/Filme/a.zip")).toBe("D:/Filme");
    expect(dirOf("\\\\nas\\freigabe\\x\\a.zip")).toBe("\\\\nas\\freigabe\\x");
    expect(dirOf("/home/x/a.zip")).toBe("/home/x");
  });
  it("Laufwerk direkt: der Schraegstrich bleibt, sonst waere es kein ganzer Pfad", () => {
    expect(dirOf("D:\\a.zip")).toBe("D:\\");
    expect(dirOf("/a.zip")).toBe("/");
  });
  it("ohne vollen Pfad nichts senden (Chromium kennt ihn anfangs nicht)", () => {
    for (const p of ["", null, undefined, "a.zip", "ordner\\a.zip", "ordner/a.zip", "D:a.zip", "\\a.zip", "\\\\nas\\a.zip"]) expect(dirOf(p), String(p)).toBe(null);
  });
});

describe("cookieQuery", () => {
  const url = "https://a.de/x";
  it("Cookies aus dem Fenster, in dem der Download startete", () => {
    expect(cookieQuery({}, url, true)).toEqual({ url });
    expect(cookieQuery({ incognito: true }, url, true)).toEqual({ url, storeId: "firefox-private" });
    expect(cookieQuery({ incognito: true }, url, false)).toEqual({ url, storeId: "1" });
    expect(cookieQuery({ cookieStoreId: "firefox-container-2" }, url, true)).toEqual({ url, storeId: "firefox-container-2" });
  });
});

describe("Kontextmenue: ein Eintrag fuer alles", () => {
  it("Auswahl hat Vorrang (auch wenn ein Link markiert ist)", () => {
    expect(menuAction({ selectionText: "x", linkUrl: "https://a.de/1" })).toBe("selection");
  });
  it("sonst Link, dann Medien, sonst ganze Seite", () => {
    expect(menuAction({ linkUrl: "https://a.de/1", srcUrl: "https://a.de/b.jpg" })).toBe("link");
    expect(menuAction({ srcUrl: "https://a.de/b.jpg", mediaType: "image" })).toBe("media");
    expect(menuAction({ pageUrl: "https://a.de/" })).toBe("page");
    expect(menuAction({ selectionText: "   " , pageUrl: "https://a.de/"})).toBe("page");
  });
  it("passender Text", () => {
    expect(menuTitle(["selection", "link"])).toBe("Markierte Links mit Velo laden");
    expect(menuTitle(["link"])).toBe("Link mit Velo laden");
    expect(menuTitle(["video"])).toBe("Video mit Velo laden");
    expect(menuTitle(["image"])).toBe("Bild mit Velo laden");
    expect(menuTitle(["page"])).toBe("Downloads dieser Seite finden");
  });
});

describe("Klick-Links", () => {
  const page = "https://h.example/datei";
  it("Knopf oder Skript-Link wird geklickt, echte Links bleiben Links", () => {
    expect(menuAction({ linkUrl: "https://h.example/datei#", pageUrl: page })).toBe("click");
    expect(menuAction({ linkUrl: "javascript:go()", pageUrl: page })).toBe("click");
    expect(menuAction({ pageUrl: page }, "button")).toBe("click");
    expect(menuAction({ linkUrl: "https://h.example/a.zip", pageUrl: page }, "button")).toBe("link");
    expect(menuAction({ selectionText: "x", pageUrl: page }, "button")).toBe("selection");
    expect(menuAction({ pageUrl: page })).toBe("page");
  });
  it("Schluessel hinter # gehoert zum Link", () => {
    expect(isRealLink("https://cloud.example/file/1#key", page)).toBe(true);
    expect(isRealLink("magnet:?xt=urn:btih:1", page)).toBe(true);
    expect(isRealLink("", page)).toBe(false);
  });
});

describe("Referer", () => {
  it("geht immer ohne Fragment raus", () => {
    expect(grabHeaders("https://h.example/x?a=1#velo-job=geheim", "")).toEqual([["Referer", "https://h.example/x?a=1"]]);
  });
});

describe("Auftraege von Velo", () => {
  const t = "0123456789abcdef0123456789abcdef";
  it("Kennung nur in genau diesem Format", () => {
    expect(jobToken(`https://h.example/x#velo-job=${t}`)).toBe(t);
    expect(jobToken(`https://h.example/x#teil&velo-job=${t}`)).toBe(t);
    expect(jobToken(`https://h.example/x?velo-job=${t}`)).toBe(null);
    expect(jobToken("https://h.example/x#velo-job=kurz")).toBe(null);
    expect(jobToken(undefined)).toBe(null);
  });
  it("Subdomains gehoeren zur selben Seite", () => {
    expect(siteOf("https://cdn7.h.example/x")).toBe("h.example");
    expect(siteOf("https://a.co.uk/")).toBe("a.co.uk");
    expect(siteOf("http://127.0.0.1:8080/")).toBe("127.0.0.1");
    expect(siteOf("")).toBe("");
  });
  it("Download wird dem richtigen Auftrag zugeordnet", () => {
    const now = 1_000_000;
    const a = { key: "1", sites: ["h.example"], clickedAt: now - 1000 };
    const b = { key: "2", sites: ["andere.example"], clickedAt: now - 60_000 };
    const m = (o) => matchJob(item({ url: "https://cdn.example/t/9", ...o }), [a, b], now)?.key ?? null;
    expect(m({ referrer: "https://www.h.example/dl" })).toBe("1");
    expect(m({ referrer: "https://andere.example/" })).toBe("2");
    expect(m({ url: "https://s3.andere.example/f" })).toBe("2");
    expect(m({})).toBe("1"); // ohne Referer: der eine frische Klick
    expect(m({ referrer: "https://fremd.example/" })).toBe(null);
    expect(m({ referrer: "https://h.example/", mime: "text/html" })).toBe(null);
    expect(m({ referrer: "https://h.example/", byExtensionId: "x" })).toBe(null);
    expect(m({ url: "blob:https://h.example/1", referrer: "https://h.example/" })).toBe(null);
  });
  it("zwei Tabs derselben Seite: die Kennung im Referer entscheidet, nicht der letzte Klick", () => {
    const now = 1_000_000;
    const [t1, t2] = ["1".repeat(32), "2".repeat(32)];
    const a = { key: "1", token: t1, sites: ["h.example"], clickedAt: now - 2000 };
    const b = { key: "2", token: t2, sites: ["h.example"], clickedAt: now };
    const m = (referrer, jobs = [a, b]) => matchJob(item({ referrer }), jobs, now)?.key ?? null;
    expect(m(`https://h.example/eins#velo-job=${t1}`)).toBe("1");
    expect(m(`https://h.example/zwei#velo-job=${t2}`)).toBe("2");
    // Auftrag schon erledigt: nicht dem anderen Tab zuschlagen
    expect(m(`https://h.example/alt#velo-job=${"3".repeat(32)}`)).toBe(null);
    // Rechtsklick in einem solchen alten Tab zaehlt weiter
    expect(m(`https://h.example/alt#velo-job=${"3".repeat(32)}`, [a, { key: "click:9", token: null, sites: ["h.example"], clickedAt: now }])).toBe("click:9");
  });
  it("ohne Kennung im Referer entscheidet die Seite, auf der der Tab steht", () => {
    const now = 1_000_000;
    const a = { key: "1", sites: ["h.example"], page: "https://h.example/eins", clickedAt: now - 2000 };
    const b = { key: "2", sites: ["h.example"], page: "https://h.example/zwei", clickedAt: now };
    expect(matchJob(item({ referrer: "https://h.example/eins" }), [a, b], now).key).toBe("1");
    expect(matchJob(item({ referrer: "https://h.example/" }), [a, b], now).key).toBe("2");
  });
  it("ohne Referer und mit zwei frischen Klicks: lieber nicht raten", () => {
    const now = 1_000_000;
    const jobs = ["a.example", "b.example"].map((s, i) => ({ key: String(i), sites: [s], clickedAt: now }));
    expect(matchJob(item({ url: "https://x.test/1" }), jobs, now)).toBe(null);
  });
  it("wartet der Auftrag noch auf das Captcha, gehören andere Downloads der Seite dem Nutzer", () => {
    const job = { key: "1", token: t, sites: ["h.example"], page: "https://h.example/datei", clickedAt: 0 };
    expect(matchJob(item({ url: "https://cdn.h.example/rechnung.txt", referrer: "https://h.example/meine" }), [job], 1e6)).toBe(null);
    expect(matchJob(item({ url: "https://cdn.h.example/x", referrer: "https://h.example/datei" }), [job], 1e6)).toBe(job);
  });
  it("bekannter Tab entscheidet: fremde Tabs gehören nie zu einem Auftrag", () => {
    const now = 1e6;
    const job = { key: "1", token: t, sites: ["h.example"], page: "https://h.example/datei", clickedAt: now };
    const m = (o, keys) => matchJob(item({ url: "https://cdn.example/x", ...o }), [job], now, keys)?.key ?? null;
    expect(m({}, ["1", "click:1"])).toBe("1"); // ohne Referer, fremder Dateiserver
    expect(m({}, ["2", "click:2"])).toBe(null);
    expect(m({ referrer: "https://h.example/datei" }, ["2", "click:2"])).toBe(null);
    expect(m({}, ["5", "click:5", "1", "click:1"])).toBe("1"); // Tab 5 wurde aus Tab 1 geöffnet
    expect(m({ referrer: `https://h.example/datei#velo-job=${t}` }, ["2"])).toBe("1");
  });
  it("ohne Referer und ohne bekannten Tab wird kein Auftrag von Velo geraten", () => {
    const now = 1e6;
    const job = { key: "1", token: t, sites: ["h.example"], clickedAt: now - 20_000 };
    expect(matchJob(item({ url: "https://bank.example/auszug.txt" }), [job], now)).toBe(null);
  });
  it("erledigte Aufträge zählen nicht als frischer Klick", () => {
    const now = 1e6;
    const a = { key: "click:1", token: null, sites: ["a.example"], clickedAt: now, done: true };
    const b = { key: "click:2", token: null, sites: ["b.example"], clickedAt: now };
    expect(matchJob(item({ url: "https://x.test/1" }), [a, b], now)).toBe(b);
  });
});

describe("isFileResponse", () => {
  it("Datei oder Webseite", () => {
    expect(isFileResponse("application/octet-stream", null)).toBe(true);
    expect(isFileResponse("text/html; charset=utf-8", "attachment; filename=a.rar")).toBe(true);
    expect(isFileResponse("video/mp4", "")).toBe(true);
    for (const t of ["text/html", "text/plain", "application/json", "application/javascript", "image/png", "", null]) expect(isFileResponse(t, null), String(t)).toBe(false);
  });
});

describe("mayGiveBack", () => {
  it("bei gesperrtem VPN lädt der Browser nicht ersatzweise ungeschützt", () => {
    expect(mayGiveBack({ ok: false, error: "Velo läuft nicht" })).toBe(true);
    expect(mayGiveBack({ ok: false, blocked: true })).toBe(false);
    expect(mayGiveBack({ ok: true })).toBe(false);
  });
});

describe("matchLocal: Datei, die die Seite selbst baut", () => {
  const t = "0123456789abcdef0123456789abcdef";
  const now = 1e6;
  const job = (o) => ({ key: "1", token: t, sites: ["h.example"], clickedAt: now - 2000, ...o });
  it("Herkunft des Blobs gehört zu genau einem geklickten Auftrag", () => {
    const blob = item({ url: "blob:https://www.h.example/1-2-3" });
    expect(matchLocal(blob, [job()], now)?.key).toBe("1");
    expect(matchLocal(blob, [job({ clickedAt: 0 })], now)).toBe(null);
    expect(matchLocal(blob, [job({ done: true })], now)).toBe(null);
    expect(matchLocal(blob, [job({ sites: ["x.example"] })], now)).toBe(null);
    expect(matchLocal(blob, [job(), job({ key: "2" })], now)).toBe(null);
    expect(matchLocal(item({}), [job()], now)).toBe(null);
  });
  it("data: ohne Herkunft nur bei genau einem frischen Klick", () => {
    const data = item({ url: "data:application/zip;base64,AAA" });
    expect(matchLocal(data, [job()], now)?.key).toBe("1");
    expect(matchLocal(data, [job({ clickedAt: now - 60_000 })], now)).toBe(null);
    expect(matchLocal(item({ url: "data:,x", referrer: "https://x.example/" }), [job()], now)).toBe(null);
  });
});

describe("refererFor: wie der Browser selbst", () => {
  it("gleiche Herkunft ganz, fremde nur die Herkunft, nie von https nach http", () => {
    const page = "https://cloud.example/freigabe?token=GEHEIM#velo-job=x";
    expect(refererFor(page, "https://cloud.example/a.zip")).toBe("https://cloud.example/freigabe?token=GEHEIM");
    expect(refererFor(page, "https://cdn.fremd.example/a.zip")).toBe("https://cloud.example/");
    expect(refererFor(page, "https://cdn.cloud.example/a.zip")).toBe("https://cloud.example/");
    expect(refererFor(page, "http://cloud.example/a.zip")).toBe(null);
    expect(refererFor("http://a.example/x", "https://b.example/")).toBe("http://a.example/");
    expect(refererFor("https://nutzer:geheim@a.example/x", "https://a.example/y")).toBe("https://a.example/x");
    for (const p of ["", null, undefined, "about:blank", "file:///c:/x"]) expect(refererFor(p, "https://a.example/"), String(p)).toBe(null);
  });
});

describe("originPage: Seite, auf der der Nutzer geklickt hat", () => {
  const file = { url: "https://cdn.example/a.zip" };
  const tab = (url, o) => ({ url, ...o });
  it("nimmt die volle Adresse, notfalls die des Tabs", () => {
    const full = "https://forum.example/thema?id=7#beitrag-3";
    expect(originPage({ ...file, referrer: full }, tab("https://anders.example/x"))).toBe(full);
    // Chromium kuerzt den Referer auf die Herkunft
    expect(originPage({ ...file, referrer: "https://forum.example/" }, tab(full))).toBe(full);
    expect(originPage(file, tab(full))).toBe(full);
    expect(originPage({ ...file, referrer: "https://forum.example/" }, null)).toBe("https://forum.example/");
    expect(originPage({ ...file, referrer: "https://forum.example/" }, tab("about:blank"))).toBe("https://forum.example/");
    expect(originPage(file, null)).toBe(null);
  });
  it("nur http und https, ohne Zugangsdaten und ohne Kennung", () => {
    const token = "velo-job=0123456789abcdef0123456789abcdef";
    expect(originPage({ ...file, referrer: "https://nutzer:geheim@a.example/x" })).toBe("https://a.example/x");
    expect(originPage({ ...file, referrer: `https://a.example/x#${token}` })).toBe("https://a.example/x");
    expect(originPage(file, tab(`https://a.example/x#/ordner&${token}`))).toBe("https://a.example/x#/ordner");
    for (const u of ["about:blank", "file:///c:/x.html", "moz-extension://x/y.html", "chrome://newtab/", "", undefined]) expect(originPage({ ...file, referrer: u }, tab(u)), String(u)).toBe(null);
  });
  it("die Datei selbst ist keine Seite", () => {
    expect(originPage(file, tab(file.url))).toBe(null);
    expect(originPage({ url: "https://a.example/get", finalUrl: file.url }, tab("https://a.example/get#x"))).toBe(null);
  });
  it("private Fenster verraten nichts", () => {
    expect(originPage({ ...file, incognito: true, referrer: "https://a.example/x" }, tab("https://a.example/x"))).toBe(null);
    expect(originPage({ ...file, referrer: "https://a.example/x" }, tab("https://a.example/x", { incognito: true }))).toBe(null);
  });
});

describe("vpnAfter: ist in Velo ein VPN gewählt?", () => {
  it("merkt sich die Wahl aus den Antworten", () => {
    expect(vpnAfter(false, "download", { ok: false, blocked: true })).toBe(true);
    expect(vpnAfter(true, "download", { ok: true })).toBe(true); // sagt nichts darüber
    expect(vpnAfter(true, "download", { ok: false, error: "HTTP 403" })).toBe(true);
    expect(vpnAfter(undefined, "ping", { ok: true })).toBe(undefined);
    // Velo nicht erreichbar und trotzdem nicht gesperrt: dann ist keins gewählt
    expect(vpnAfter(true, "ping", { ok: false, error: "Velo läuft nicht" })).toBe(false);
  });
  it("eine ausdrückliche Angabe gilt immer", () => {
    expect(vpnAfter(true, "job", { ok: true, vpn: false })).toBe(false);
    expect(vpnAfter(false, "job", { ok: true, vpn: true })).toBe(true);
  });
});

describe("opensAsDownload", () => {
  it("Dateien ja, alles was der Browser anzeigt nein", () => {
    expect(opensAsDownload(200, "text/html", "attachment; filename=a.docx")).toBe(true);
    for (const t of ["application/octet-stream", "binary/octet-stream", "application/zip", "application/x-unbekannt", "application/vnd.ms-excel"]) expect(opensAsDownload(200, t, ""), t).toBe(true);
    for (const t of ["text/html; charset=utf-8", "text/plain", "image/png", "video/mp4", "application/pdf", "application/json", "application/ld+json", "application/xhtml+xml", "application/javascript", "", null]) expect(opensAsDownload(200, t, null), String(t)).toBe(false);
    expect(opensAsDownload(302, "application/zip", "")).toBe(false);
    expect(opensAsDownload(404, "application/octet-stream", "")).toBe(false);
  });
});

describe("Name vom Server", () => {
  it("aus Content-Disposition oder Adresse", () => {
    expect(responseName("https://a.de/x", 'attachment; filename="Film 1.zip"')).toBe("Film 1.zip");
    expect(responseName("https://a.de/x", "attachment; filename=a.zip; size=3")).toBe("a.zip");
    expect(responseName("https://a.de/x", "attachment; filename=\"a.zip\"; filename*=UTF-8''Gr%C3%B6%C3%9Fe.zip")).toBe("Größe.zip");
    expect(responseName("https://a.de/d/b%20c.zip?x=1#y", "")).toBe("b c.zip");
    expect(responseName("https://a.de/%E0%A4%A", "")).toBe("%E0%A4%A");
    expect(responseName("https://a.de/", null)).toBe(null);
  });
  it("Firefox zählt vorhandene Namen hoch: Velo bekommt den eigentlichen", () => {
    expect(plainName("D:\\x\\film(1).zip", "film.zip")).toBe("film.zip");
    expect(plainName("film (2).tar.gz", "film.tar.gz")).toBe("film.tar.gz");
    // heißt auf dem Server wirklich so, oder der Nutzer hat selbst umbenannt
    expect(plainName("film(1).zip", "film(1).zip")).toBe("film(1).zip");
    expect(plainName("Urlaub(1).zip", "film.zip")).toBe("Urlaub(1).zip");
    expect(plainName("film(1).zip", null)).toBe("film(1).zip");
    expect(plainName("", "film.zip")).toBe(null);
  });
});

describe("isPrivateHost", () => {
  it("Heimnetz und eigener Rechner", () => {
    for (const h of ["localhost", "x.localhost", "127.0.0.9", "10.1.2.3", "172.16.0.1", "172.31.9.9", "192.168.1.1", "169.254.1.1", "100.64.0.1", "0.0.0.0", "[::1]", "[::]", "[fd00::1]", "[fe80::1]", "[::ffff:192.168.1.1]", "nas.local", "router"])
      expect(isPrivateHost(`http://${h}/x`), h).toBe(true);
    for (const h of ["example.com", "172.32.0.1", "11.0.0.1", "192.169.1.1", "100.128.0.1", "[2001:db8::1]", "fd.example", "10.example.com"]) expect(isPrivateHost(`http://${h}/x`), h).toBe(false);
    expect(isPrivateHost("http://3232235777/")).toBe(true); // 192.168.1.1 als Zahl
    expect(isPrivateHost("kaputt")).toBe(true);
  });
});
