import { afterEach, describe, expect, it, vi } from "vitest";

const invoke = vi.hoisted(() => vi.fn(async () => {}));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));

import { explain, report, simplify } from "./errors";
import { i18n } from "./i18n.svelte";

const net = (cause: string) => `Netzwerkfehler: error sending request for url (h.example): ${cause}`;

describe("verständliche Fehler", () => {
  afterEach(() => void (i18n.lang = "de"));

  it("Antworten des Servers", () => {
    expect(simplify("Server antwortet mit Status 403")).toMatch(/verweigert den Zugriff.*neuen/);
    expect(simplify("Server antwortet mit Status 404")).toMatch(/gibt es unter dieser Adresse nicht/);
    expect(simplify("Server antwortet mit Status 410")).toMatch(/gelöscht/);
    for (const code of [500, 502, 503, 504]) expect(simplify(`Server antwortet mit Status ${code}`)).toMatch(/später/);
    expect(simplify("Netzwerkfehler: HTTP 502")).toMatch(/später/);
    expect(simplify("Server antwortet mit Status 418")).toBe("Server antwortet mit Status 418");
  });

  it("Verbindung", () => {
    expect(simplify(net("client error (Connect): tcp connect error: Verweigert. (os error 10061)"))).toMatch(/nimmt keine Verbindung an/);
    expect(simplify(net("operation timed out"))).toMatch(/nicht rechtzeitig/);
    expect(simplify(net("tcp connect error (os error 10060)"))).toMatch(/nicht rechtzeitig/);
    expect(simplify(net("client error (Connect): dns error: Der angegebene Host ist unbekannt. (os error 11001)"))).toMatch(/nicht zu finden/);
    expect(simplify(net("invalid peer certificate: Expired"))).toMatch(/Zertifikat/);
    expect(simplify(net("Die Zertifikatkette … (os error -2146762487)"))).toMatch(/Zertifikat/);
    expect(simplify(net("connection closed before message completed"))).toMatch(/unterbrochen/);
    expect(simplify(net("etwas anderes"))).toMatch(/nicht erreichbar/);
    expect(simplify("Zeitüberschreitung beim Lesen")).toMatch(/nicht rechtzeitig/);
    expect(simplify("Verbindung vorzeitig beendet")).toMatch(/unterbrochen/);
  });

  it("hat der Server geantwortet, liegt es nicht am Internet", () => {
    const loop = "Netzwerkfehler: error following redirect for url (h.example): zu viele Weiterleitungen";
    expect(simplify(loop)).toMatch(/leitet im Kreis weiter/);
    expect(simplify(net("client error (SendRequest): invalid HTTP version parsed"))).toMatch(/fehlerhaft geantwortet/);
    expect(simplify("Netzwerkfehler: request or response body error for url (h.example): invalid chunk size")).toMatch(/fehlerhaft geantwortet/);
    expect(simplify("Netzwerkfehler: error decoding response body: expected value")).toMatch(/fehlerhaft geantwortet/);
    // Unbekanntes lieber im Original als falsch
    expect(simplify("Netzwerkfehler: builder error: seltsam")).toBe("Netzwerkfehler: builder error: seltsam");
    // Der Name des Servers entscheidet nicht
    expect(simplify(loop.replace("h.example", "reset.timeout.example"))).toMatch(/leitet im Kreis weiter/);
    i18n.lang = "en";
    expect(explain(loop)).toMatch(/redirects in a circle/);
  });

  it("Dateien, der Anfang der Meldung bleibt", () => {
    expect(simplify("Dateifehler: Zugriff verweigert (os error 5)")).toMatch(/^Windows verweigert den Zugriff/);
    expect(simplify("Dateifehler: Der Prozess kann nicht zugreifen, sie wird verwendet. (os error 32)")).toMatch(/^Ein anderes Programm/);
    expect(simplify("Dateifehler: Zu lang (os error 206)")).toMatch(/^Der Pfad ist zu lang/);
    expect(simplify("Dateifehler: Voll (os error 112)")).toMatch(/kein Platz/);
    expect(simplify("In „D:\\x“ darf Velo nicht schreiben: Zugriff verweigert (os error 5)")).toMatch(/^In „D:\\x“ darf Velo nicht schreiben: Windows verweigert/);
    expect(simplify("Nicht geladen: „a.zip“. Dateifehler: Zugriff verweigert (os error 5)")).toMatch(/^Nicht geladen: „a\.zip“\. Windows verweigert/);
    expect(simplify("Dateifehler: Seltsam (os error 4711)")).toBe("Dateifehler: Seltsam (os error 4711)");
  });

  it("schon Verständliches bleibt", () => {
    for (const text of ["Datei nicht mehr da", "Server ausgelastet oder Verbindungslimit erreicht (Status 503)", "Netzwerkfehler: zu viele Weiterleitungen"]) expect(simplify(text)).toBe(text);
    expect(simplify("Netzwerkfehler: Der Hoster antwortet zu langsam.")).toBe("Der Hoster antwortet zu langsam.");
  });

  it("gibt es auch auf Englisch, auch verschachtelt", () => {
    i18n.lang = "en";
    expect(explain("Server antwortet mit Status 403")).toMatch(/^The server denied access/);
    expect(explain("Nicht geladen: „a.zip“. Server antwortet mit Status 404")).toMatch(/^Not downloaded: “a\.zip”\. There is no file at this address/);
    expect(explain("In „D:\\x“ darf Velo nicht schreiben: Zugriff verweigert (os error 5)")).toMatch(/^Velo is not allowed to write to “D:\\x”: Windows denied access/);
  });

  it("report schickt die Ursache ins Protokoll", () => {
    expect(report(new Error("Dateifehler: Zugriff verweigert (os error 5)"))).toMatch(/^Windows verweigert/);
    expect(invoke).toHaveBeenCalledWith("log_error", { text: "Dateifehler: Zugriff verweigert (os error 5)" });
  });
});
