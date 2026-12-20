// Technische Fehler aus dem Kern in einfachen Worten, mit einem Hinweis, was man tun kann.
// Die technische Ursache steht im Protokoll.

import { invoke } from "@tauri-apps/api/core";
import { trm } from "./i18n.svelte";

interface Rule {
  on: RegExp;
  d: string;
}

const TIMEOUT = { on: /timed? ?out|\b10060\b/i, d: "Der Server antwortet nicht rechtzeitig. Prüfe deine Internetverbindung oder versuche es später noch einmal." };
const BROKEN = { on: /\b1005[34]\b|reset|closed|incomplete|unexpected eof/i, d: "Die Verbindung wurde unterbrochen. Versuche es noch einmal." };
const CIRCLE = { on: /error following redirect/i, d: "Die Adresse leitet im Kreis weiter. Öffne die Seite im Browser und starte den Download dort." };
// Der Server hat geantwortet, die Internetverbindung ist in Ordnung
const GARBLED = { on: /\bparsed?\b|\binvalid\b|body error|error decoding/i, d: "Der Server hat fehlerhaft geantwortet. Versuche es später noch einmal." };
const UNREACHABLE = { on: /error sending request|\(Connect\)/i, d: "Der Server ist nicht erreichbar. Prüfe deine Internetverbindung." };

const HTTP: Rule[] = [
  { on: /401/, d: "Der Server verlangt eine Anmeldung. Öffne die Seite im Browser, melde dich an und starte den Download dort." },
  { on: /403/, d: "Der Server verweigert den Zugriff. Oft ist der Link abgelaufen: Hole dir auf der Seite einen neuen." },
  { on: /404/, d: "Die Datei gibt es unter dieser Adresse nicht. Prüfe den Link auf der Seite." },
  { on: /410/, d: "Der Anbieter hat die Datei gelöscht. Suche eine andere Quelle." },
  { on: /5\d\d/, d: "Der Server hat gerade ein Problem. Versuche es später noch einmal." },
];

const NETWORK: Rule[] = [
  CIRCLE,
  { on: /certificate|unknownissuer|\bCERT_|\bSEC_E_|-2146(?:762|893)\d{3}/i, d: "Die Verbindung ist nicht sicher: Das Zertifikat des Servers stimmt nicht. Prüfe die Adresse sowie Datum und Uhrzeit am PC." },
  { on: /\b10061\b|refused/i, d: "Der Server nimmt keine Verbindung an. Versuche es später noch einmal." },
  { on: /dns error|\b1100[1-4]\b/i, d: "Die Adresse ist nicht zu finden. Prüfe deine Internetverbindung und den Link." },
  TIMEOUT,
  BROKEN,
  GARBLED,
  UNREACHABLE,
];

/** Fehlernummern von Windows */
const FILE: Rule[] = [
  { on: /^5$/, d: "Windows verweigert den Zugriff. Prüfe, ob du dort speichern darfst, oder wähle einen anderen Ordner." },
  { on: /^3[23]$/, d: "Ein anderes Programm benutzt die Datei gerade. Schließe es und versuche es noch einmal." },
  { on: /^206$/, d: "Der Pfad ist zu lang. Wähle einen kürzeren Ordner oder Dateinamen." },
  { on: /^(39|112)$/, d: "Auf dem Laufwerk ist kein Platz mehr. Schaffe Platz und versuche es noch einmal." },
  { on: /^(3|15|21|53|55|67|1167)$/, d: "Der Ordner ist nicht erreichbar. Prüfe, ob das Laufwerk verbunden ist." },
  { on: /^19$/, d: "Das Laufwerk ist schreibgeschützt. Wähle einen anderen Ordner." },
  { on: /^22[56]$/, d: "Dein Virenschutz hat die Datei gesperrt. Prüfe dort, warum, bevor du es noch einmal versuchst." },
];

const pick = (rules: Rule[], text: string) => rules.find((r) => r.on.test(text))?.d;

/** Deutsch bleibt Deutsch: `trm` übersetzt danach. Unbekanntes bleibt, wie es ist. */
export function simplify(message: string): string {
  return message
    .replace(/Server antwortet mit Status (\d{3})/g, (all, code: string) => pick(HTTP, code) ?? all)
    .replace(/Netzwerkfehler: ([\s\S]*)$/, (all, cause: string) => {
      // Schon verständlich, etwa „Der Hoster antwortet zu langsam.“
      if (/Netzwerkschnittstelle|^Der Hoster/.test(cause)) return cause;
      const status = /HTTP (\d{3})$/.exec(cause);
      // Der Name des Servers entscheidet nicht mit
      return (status ? pick(HTTP, status[1]) : pick(NETWORK, cause.replace(/ for url \([^)]*\)/g, ""))) ?? all;
    })
    .replace("Zeitüberschreitung beim Lesen", TIMEOUT.d)
    .replace("Verbindung vorzeitig beendet", BROKEN.d)
    .replace(/((?:“\.)?\s*)(?:Dateifehler: )?[^:„“]*\(os error (\d+)\)$/, (all, space: string, code: string) => {
      const text = pick(FILE, code);
      return text ? space + text : all;
    });
}

/** Meldung für den Nutzer in seiner Sprache */
export const explain = (message: unknown): string => trm(simplify(String(message)));

/** Wie `explain`, für einen gescheiterten Befehl: Die Ursache kommt ins Protokoll. */
export function report(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error);
  void Promise.resolve(invoke("log_error", { text })).catch(() => {});
  return explain(text);
}
