// Netzwerkadapter für die Einstellungen abfragen und ehrlich anzeigen, was bekannt ist.

import { explain } from "./errors";
import { tr } from "./i18n.svelte";
import type { NetInterface } from "./types";

export interface ProbeState {
  /** `slow`: die Abfrage läuft noch, dauert aber auffällig lange */
  phase: "searching" | "slow" | "error" | "ok";
  /** letzte bekannte Adapter */
  list: NetInterface[];
  error: string;
}

export const SEARCHING: ProbeState = { phase: "searching", list: [], error: "" };

const SLOW_MS = 3000;

export class InterfaceProbe {
  #state = SEARCHING;
  #open = false;
  #timer: ReturnType<typeof setTimeout> | undefined;
  #fetch: () => Promise<NetInterface[]>;
  #changed: (s: ProbeState) => void;

  constructor(fetch: () => Promise<NetInterface[]>, changed: (s: ProbeState) => void) {
    this.#fetch = fetch;
    this.#changed = changed;
  }

  /** Neue Abfrage, außer die letzte ist noch offen. */
  poll() {
    if (this.#open) return;
    this.#open = true;
    this.#watch();
    void this.#run();
  }

  /** Vom Nutzer: wieder „wird gesucht“ zeigen. Eine offene Abfrage läuft weiter. */
  retry() {
    this.#set({ phase: "searching", error: "" });
    this.poll();
    this.#watch();
  }

  async #run() {
    try {
      this.#set({ phase: "ok", list: await this.#fetch(), error: "" });
    } catch (e) {
      this.#set({ phase: "error", error: String(e) });
    } finally {
      clearTimeout(this.#timer);
      this.#open = false;
    }
  }

  #watch() {
    clearTimeout(this.#timer);
    this.#timer = setTimeout(() => this.#set({ phase: "slow" }), SLOW_MS);
  }

  #set(patch: Partial<ProbeState>) {
    this.#state = { ...this.#state, ...patch };
    this.#changed(this.#state);
  }
}

/** Hinweis unter der Liste, `null` wenn alles bekannt ist. */
export function probeHint(s: ProbeState): { text: string; retry: boolean } | null {
  switch (s.phase) {
    case "searching": return { text: tr("Adapter werden gesucht …"), retry: false };
    case "slow": return { text: tr("Windows antwortet nicht auf die Adapterabfrage."), retry: true };
    case "error": return { text: tr("Die Adapter lassen sich nicht abfragen: {error}", { error: explain(s.error) }), retry: true };
    case "ok": return s.list.length ? null : { text: tr("Windows meldet keinen aktiven Netzwerkadapter."), retry: true };
  }
}

/** Gespeicherter Adapter: in der Liste, sicher weg oder noch unklar? */
export function savedStatus(name: string, s: ProbeState): "listed" | "missing" | "checking" {
  if (s.list.some((i) => i.name === name)) return "listed";
  return s.phase === "ok" ? "missing" : "checking";
}

/** Zurück auf „Alle Schnittstellen“ schaltet den Kill-Switch aus. */
export const dropsProtection = (from: string | null, to: string | null) => from !== null && to === null;
