// Was Velo über die Teile eines Archivs sagt und welche davon neu geladen werden.

import { tr } from "./i18n.svelte";
import { archiveParts } from "./listactions";
import type { ArchiveTest, Item, PartProblem } from "./types";

/** Antwort nach „Abbrechen“: kein Fehler */
export const CANCELLED = "Abgebrochen";

export function problemText({ kind, detail }: PartProblem): string {
  switch (kind) {
    case "missing": return tr("fehlt");
    case "loading": return tr("lädt noch");
    case "stopped": return tr("nicht fertig geladen");
    case "size": return tr("falsche Größe");
    case "same": return tr("gleicher Inhalt wie {name}", { name: detail ?? "" });
    case "other": return tr("enthält in Wahrheit Teil {n}", { n: detail ?? "" });
    case "damaged": return tr("beschädigt");
    case "suspect": return tr("möglicherweise beschädigt");
  }
}

/** Nur was in der Liste steht. Was schon lädt, braucht keinen zweiten Anlauf. */
export const reloadable = (p: PartProblem) => p.id !== null && p.kind !== "loading";

/** Angehaltene laden weiter, alle anderen von vorn. */
export function reloadPlan(problems: PartProblem[]): { again: number[]; resume: number[] } {
  const ids = (stopped: boolean) => problems.filter((p) => reloadable(p) && (p.kind === "stopped") === stopped).map((p) => p.id!);
  return { again: ids(false), resume: ids(true) };
}

/** Steht dort etwas, das der Nutzer noch nicht weiß? Was die Prüfung schon beanstandet hat, weiß er. */
export function hasNew(seen: PartProblem[], now: PartProblem[]): boolean {
  const known = (p: PartProblem, s: PartProblem) =>
    s.name === p.name && (s.kind === "damaged" || s.kind === "suspect" || (s.kind === p.kind && s.detail === p.detail));
  return now.some((p) => !seen.some((s) => known(p, s)));
}

/** Was der Dialog über ein Archiv weiß */
export interface Findings {
  parts: number;
  problems: PartProblem[];
  /** Ergebnis von „Prüfen“, gilt nur, solange sich an den Teilen nichts ändert */
  result: ArchiveTest | null;
  /** Stand der Teile, zu dem das alles gehört */
  look: string;
}

export const NO_FINDINGS: Findings = { parts: 1, problems: [], result: null, look: "" };

/** Nach einem frischen Blick auf die Teile. Ohne Änderung bleibt alles, auch das Ergebnis der Prüfung. */
export function lookedAt(old: Findings, parts: number, problems: PartProblem[]): Findings {
  const look = JSON.stringify([parts, problems]);
  return look === old.look ? old : { parts, problems, result: null, look };
}

export const tested = (result: ArchiveTest): Findings => ({
  parts: result.parts,
  problems: result.problems,
  result,
  look: JSON.stringify([result.parts, result.look]),
});

/** Ändert sich, sobald ein Teil dieses Archivs fertig wird, stehen bleibt oder dazukommt. */
export function partStates(id: number, items: Pick<Item, "id" | "state" | "filename" | "path">[]): string {
  const own = items.find((i) => i.id === id);
  const state = (i: Pick<Item, "state">) => (i.state === "running" ? "queued" : i.state);
  return own ? archiveParts(own, items).map((i) => `${i.id} ${state(i)}`).join() : "";
}
