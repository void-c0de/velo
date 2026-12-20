// Sprache der Erweiterung: Deutsch bei deutschem Browser, sonst Englisch.
// Der deutsche Text ist der Schlüssel. Meldungen von Velo stehen in core.en.js.

import { CORE_EN } from "./core.en.js";

export const EN = {
  // Kontextmenü
  "Mit Velo laden": "Download with Velo",
  "Markierte Links mit Velo laden": "Download selected links with Velo",
  "Link mit Velo laden": "Download link with Velo",
  "Video mit Velo laden": "Download video with Velo",
  "Audio mit Velo laden": "Download audio with Velo",
  "Bild mit Velo laden": "Download image with Velo",
  "Downloads dieser Seite finden": "Find downloads on this page",

  // Fenster der Erweiterung
  "prüfe …": "checking…",
  "verbunden · {version}": "connected · {version}",
  "nicht verbunden": "not connected",
  "Downloads übernehmen": "Take over downloads",
  "Browser-Downloads an Velo geben": "Send browser downloads to Velo",
  "Unbekannte Typen ab (MB)": "Unknown file types from (MB)",
  "Nie übernehmen von (Hosts)": "Never take over from (hosts)",
  "z. B. example.com, bank.de": "e.g. example.com, bank.com",
  "Velo ist deinstalliert oder ich nutze kein VPN mehr: Sperre aufheben": "I uninstalled Velo or no longer use a VPN: remove the block",
  "Tipp: Text mit Links markieren → Rechtsklick → „Markierte Links mit Velo laden“.": "Tip: Select text containing links → right-click → “Download selected links with Velo”.",
  "sammle Links …": "collecting links…",
  "{what} an Velo geschickt": "{what} sent to Velo",
  "An Velo geschickt": "Sent to Velo",
  Fehler: "Error",

  // Meldungen am Symbol
  übernommen: "taken over",
  "wartet auf den Download": "waiting for the download",
  "Velo-Host antwortet nicht": "The Velo host is not responding",
  "Keine Antwort": "No response",
  "In Velo ist ein VPN gewählt, aber Velo ist nicht erreichbar. Der Browser lädt deshalb nicht. ({error})":
    "A VPN is selected in Velo, but Velo cannot be reached. The browser will not download for that reason. ({error})",
  "Velo-Host nicht registriert. Bitte die Einrichtung in Velo ausführen.": "The Velo host is not registered. Please start Velo once.",
  "Seite bitte einmal neu laden": "Please reload the page once",
  "Klick nicht möglich: {error}": "Could not click: {error}",
  "Keine Links auf dieser Seite": "No links on this page",
  "Seite nicht lesbar: {error}": "Could not read the page: {error}",
  "Der Browser speichert in {dir}.": "The browser is saving to {dir}.",
  "Auch der Browser kann nicht laden: {error}": "The browser cannot download it either: {error}",
  "Velo hat abgelehnt.": "Velo declined.",
};

const ALL = { ...CORE_EN, ...EN };

/** Sprache des Browsers. Ohne Angabe (Tests) Deutsch. */
export function english() {
  const ui = (globalThis.browser ?? globalThis.chrome)?.i18n?.getUILanguage?.();
  return !!ui && !/^de\b/i.test(ui);
}

/** Eigener Text mit `{platzhalter}` */
export function tr(de, params = {}) {
  const text = english() ? (ALL[de] ?? de) : de;
  return text.replace(/\{(\w+)\}/g, (all, name) => String(params[name] ?? all));
}

const escape = (s) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Muster mit dem meisten festen Text zuerst */
const PATTERNS = Object.entries(CORE_EN)
  .filter(([de]) => /\{[^}]*\}/.test(de))
  .map(([de, en]) => ({ parts: de.split(/\{[^}]*\}/), en }))
  .sort((a, b) => b.parts.join("").length - a.parts.join("").length)
  .map(({ parts, en }) => ({ re: new RegExp(`^${parts.map(escape).join("([\\s\\S]*?)")}$`), en }));

/** Meldung von Velo übersetzen. Velo antwortet immer auf Deutsch. */
export function trm(message) {
  const text = String(message);
  if (!english()) return text;
  if (ALL[text]) return ALL[text];
  for (const { re, en } of PATTERNS) {
    const m = re.exec(text);
    if (!m) continue;
    let i = 1;
    return en.replace(/\{[^}]*\}/g, () => trm(m[i++]));
  }
  return text;
}

/** Alle festen Texte einer Seite der Erweiterung */
export function translatePage(doc) {
  doc.documentElement.lang = english() ? "en" : "de";
  const walk = doc.createTreeWalker(doc.body, 4); // nur Textknoten
  while (walk.nextNode()) {
    const text = walk.currentNode.data.trim();
    if (ALL[text]) walk.currentNode.data = walk.currentNode.data.replace(text, () => tr(text));
  }
  for (const el of doc.querySelectorAll("[placeholder]")) el.placeholder = tr(el.placeholder);
}
