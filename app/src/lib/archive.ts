// Was Velo über Archive und ihre Teile sagt und welche davon neu geladen werden.

import { explain } from "./errors";
import { tr } from "./i18n.svelte";
import { archiveParts } from "./listactions";
import type { ArchiveJob, ArchiveTest, Item, PartProblem } from "./types";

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

/**
 * „Entpacken“ im Fenster. `true`: Der Auftrag ist abgegeben, das Fenster kann zu.
 * `look`: noch einmal nach den Teilen sehen, meldet Neues. `open`: Das Fenster zeigt noch dieses Archiv.
 */
export async function handOver(x: {
  problems: PartProblem[];
  clean: boolean;
  look: () => Promise<boolean>;
  open: () => boolean;
  send: (force: boolean) => Promise<unknown>;
}): Promise<boolean> {
  // Was der Knopf beim Klick sagte: „Trotzdem entpacken“, oder 7-Zip fand keinen Fehler
  const force = x.problems.length > 0 || x.clean;
  // Seit dem Öffnen kann ein Teil verschwunden sein
  if (!x.clean && (await x.look())) return false;
  if (!x.open()) return false;
  await x.send(force);
  return true;
}

/** Warum das Fenster ein Passwort will. `saved`: so viele sind gemerkt. */
export const passwordReason = (error: string | null, saved: number) =>
  error ? explain(error) : tr(saved ? "Kein gemerktes Passwort passt." : "Das Archiv ist mit einem Passwort geschützt.");

/** Ändert sich, sobald ein Teil dieses Archivs fertig wird, stehen bleibt oder dazukommt. */
export function partStates(id: number, items: Pick<Item, "id" | "state" | "filename" | "path">[]): string {
  const own = items.find((i) => i.id === id);
  const state = (i: Pick<Item, "state">) => (i.state === "running" ? "queued" : i.state);
  return own ? archiveParts(own, items).map((i) => `${i.id} ${state(i)}`).join() : "";
}

/** Was den Nutzer braucht, steht oben */
const URGENCY: ArchiveJob["status"][] = ["password", "problem", "running", "cleaning", "offered", "waiting", "done"];

export const byUrgency = (jobs: ArchiveJob[]) => [...jobs].sort((a, b) => URGENCY.indexOf(a.status) - URGENCY.indexOf(b.status));

/** Velo arbeitet schon daran oder hat es vor. */
export const underway = (j: ArchiveJob) => ["waiting", "running", "cleaning"].includes(j.status);

/** Stand in der Zeile, ohne Prozente. `stopping`: „Abbrechen“ ist geklickt. */
export function jobText(j: ArchiveJob, stopping = false): string {
  switch (j.status) {
    case "offered": return tr("fertig geladen");
    case "waiting": return tr("wartet");
    case "running": return tr(stopping ? "Wird abgebrochen …" : "Wird entpackt …");
    case "cleaning": return tr("räumt auf …");
    case "password": return tr("Passwort nötig");
    case "problem": return j.error ? explain(j.error) : tr("Teile fehlen, laden noch oder sind beschädigt");
    case "done": return [tr("entpackt"), ...(j.note ? [explain(j.note)] : [])].join(" · ");
  }
}
