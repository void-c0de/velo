// Texte der Hinweise. Viele gleichartige Ereignisse werden zu einer Meldung.

import { tr, trm, trn } from "./i18n.svelte";
import type { Added } from "./types";

export interface Notice {
  kind: "info" | "error" | "success";
  text: string;
}

/** Ergebnis beim Hinzufügen mehrerer Links */
export interface AddSummary {
  new: number;
  resumed: number;
  already: number;
  /** kommen über den Browser */
  browser: number;
  errors: string[];
}

export function describeBatch(s: AddSummary): Notice | null {
  const all: [number, string][] = [
    [s.new, "{n} hinzugefügt"],
    [s.resumed, "{n} fortgesetzt"],
    [s.already, "{n} schon vorhanden"],
    [s.browser, "{n} über den Browser"],
    [s.errors.length, "{n} fehlgeschlagen"],
  ];
  const parts = all.filter(([n]) => n);
  if (!parts.length) return null;
  const text = parts.map(([n, label]) => tr(label, { n })).join(", ");
  if (s.errors.length) return { kind: "error", text: `${text}. ${s.errors[0]}` };
  return { kind: s.new + s.resumed > 0 ? "success" : "info", text };
}

export function describeAdded(list: { name: string; how: Added }[], fromBrowser = false): Notice | null {
  if (list.length === 1) {
    const { name, how } = list[0];
    if (how === "already") return { kind: "info", text: tr("Schon geladen oder in der Liste: {name}", { name }) };
    if (how === "resumed") return { kind: "success", text: tr("Wird fortgesetzt: {name}", { name }) };
    return { kind: "success", text: tr(fromBrowser ? "Vom Browser übernommen: {name}" : "Hinzugefügt: {name}", { name }) };
  }
  const n = (how: Added) => list.filter((e) => e.how === how).length;
  const sum = describeBatch({ new: n("new"), resumed: n("resumed"), already: n("already"), browser: 0, errors: [] });
  return sum && fromBrowser ? { ...sum, text: tr("Vom Browser: {text}", { text: sum.text }) } : sum;
}

export function describeFinished(names: string[]): Notice {
  const last = names[names.length - 1];
  return { kind: "success", text: trn(names.length, "Fertig: {last}", "{n} Downloads fertig, zuletzt {last}", { last }) };
}

export function describeFailed(list: { name: string; error: string }[]): Notice {
  const { name, error } = list[list.length - 1];
  const last = `${name}: ${trm(error)}`;
  return { kind: "error", text: list.length === 1 ? last : tr("{n} Downloads fehlgeschlagen, zuletzt {last}", { n: list.length, last }) };
}

export function describeNotRemoved(list: { name: string; reason: string }[]): Notice {
  const { name, reason } = list[list.length - 1];
  const last = `${name}. ${trm(reason)}`;
  return { kind: "error", text: trn(list.length, "Nicht entfernt: {last}", "{n} Einträge nicht entfernt, zuletzt {last}", { last }) };
}

/** Höchstens `max` Hinweise gleichzeitig, die ältesten weichen. */
export function capToasts<T>(list: T[], max: number): T[] {
  return list.length > max ? list.slice(-max) : list;
}
