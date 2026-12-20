// Sprache der Oberfläche. Der deutsche Text steht im Code und ist zugleich der Schlüssel,
// die Übersetzungen stehen in en.ts (Oberfläche) und core.en.ts (Meldungen aus dem Kern).

import { CORE_EN } from "./core.en";
import { EN } from "./en";

export type Lang = "de" | "en";
/** Einstellung des Nutzers, „auto“ folgt Windows */
export type LangSetting = "auto" | Lang;
export type Params = Record<string, string | number>;

const ALL: Record<string, string> = { ...CORE_EN, ...EN };

class I18n {
  lang = $state<Lang>("de");
  /** für Zahlen und Uhrzeiten */
  locale = $derived(this.lang === "de" ? "de-DE" : "en-GB");
}

export const i18n = new I18n();

/** Deutsch nur bei deutschem Windows, sonst Englisch */
export function resolveLang(setting: LangSetting | undefined, system: string): Lang {
  if (setting === "de" || setting === "en") return setting;
  return /^de\b/i.test(system) ? "de" : "en";
}

const fill = (text: string, params?: Params) =>
  params ? text.replace(/\{(\w+)\}/g, (all, name: string) => String(params[name] ?? all)) : text;

/** Text der Oberfläche in der gewählten Sprache */
export function tr(de: string, params?: Params): string {
  return fill(i18n.lang === "en" ? (ALL[de] ?? de) : de, params);
}

/** Einzahl oder Mehrzahl. `{n}` ist die Anzahl. */
export const trn = (n: number, one: string, many: string, params?: Params): string => tr(n === 1 ? one : many, { n, ...params });

/** Zahl mit festen Nachkommastellen, deutsch mit Komma */
export const num = (v: number, digits = 0): string =>
  v.toLocaleString(i18n.locale, { minimumFractionDigits: digits, maximumFractionDigits: digits, useGrouping: false });

const escape = (s: string) => s.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Meldungen mit Platzhaltern. Die mit dem meisten festen Text zuerst. */
const PATTERNS = Object.entries(CORE_EN)
  .filter(([de]) => /\{[^}]*\}/.test(de))
  .map(([de, en]) => ({ parts: de.split(/\{[^}]*\}/), en }))
  .sort((a, b) => b.parts.join("").length - a.parts.join("").length)
  .map(({ parts, en }) => ({ re: new RegExp(`^${parts.map(escape).join("([\\s\\S]*?)")}$`), en }));

/**
 * Meldung aus dem Kern übersetzen. Der liefert immer Deutsch, so lassen sich auch gespeicherte
 * Fehler umschalten. Unbekanntes bleibt, wie es ist.
 */
export function trm(message: unknown): string {
  const text = String(message);
  if (i18n.lang === "de") return text;
  if (ALL[text]) return ALL[text];
  for (const { re, en } of PATTERNS) {
    const m = re.exec(text);
    if (!m) continue;
    let i = 1;
    // Eingesetztes kann selbst eine Meldung sein: „Dateifehler: …“
    return en.replace(/\{[^}]*\}/g, () => trm(m[i++]));
  }
  return text;
}
