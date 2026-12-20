// Dateien der Einträge: verschieben, umbenennen, verschwundene erkennen.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SvelteSet } from "svelte/reactivity";
import { num, tr, trm } from "./i18n.svelte";
import { describeMoved } from "./notices";
import { rememberFolder } from "./space";
import type { Item, Moved, MoveView, ToastAction } from "./types";

/** Was dieses Modul von der Liste braucht */
export interface Host {
  items: Item[];
  toast(kind: "info" | "error" | "success", text: string, replace?: number, stays?: boolean, action?: ToastAction): number;
  refresh(): Promise<void>;
  showInFolder(id: number): Promise<void>;
}

/** So oft höchstens wird nach verschwundenen Dateien gesehen */
const CHECK_MS = 10_000;

export class Files {
  /** Laufende und wartende Umzüge */
  moves = $state<MoveView[]>([]);
  /** Fertige, deren Datei fehlt */
  readonly missing = new SvelteSet<number>();
  /** Offener Dialog „Umbenennen“ */
  renaming = $state<number | null>(null);
  #host: Host;
  #checked = 0;

  constructor(host: Host) {
    this.#host = host;
  }

  async init() {
    await listen<MoveView[]>("velo://moves", (e) => (this.moves = e.payload));
    globalThis.window?.addEventListener?.("focus", () => void this.check());
    void this.check();
  }

  /** Sieht nach, ob fertige Dateien noch da sind, aber nicht ständig. */
  async check(now = Date.now()) {
    if (now - this.#checked < CHECK_MS) return;
    this.#checked = now;
    try {
      const gone = new Set((await invoke<number[]>("missing_files")) ?? []);
      for (const id of [...this.missing]) if (!gone.has(id)) this.missing.delete(id);
      for (const id of gone) this.missing.add(id);
    } catch {
      // Nur ein Hinweis: Beim nächsten Mal klappt es wieder
    }
  }

  isMissing(it: Pick<Item, "id" | "state">): boolean {
    return it.state === "done" && this.missing.has(it.id);
  }

  isMoving(id: number): boolean {
    return this.moves.some((m) => m.id === id);
  }

  /** Text für die Zeile, null ohne Umzug */
  text(id: number): string | null {
    const m = this.moves.find((m) => m.id === id);
    if (!m) return null;
    if (!m.active) return tr("Wartet aufs Verschieben");
    return m.total ? tr("Wird verschoben … {pct} %", { pct: num((m.done / m.total) * 100) }) : tr("Wird verschoben …");
  }

  /** Fragt nach dem Ordner und verschiebt dorthin. Wer noch nicht dran ist, lädt solange weiter. */
  async askMove(ids: number[]) {
    const items = this.#host.items.filter((i) => ids.includes(i.id) && !this.isMissing(i));
    if (!items.length) return;
    const current = items[0].path.replace(/[\\/][^\\/]*$/, "");
    try {
      const dir = await invoke<string | null>("choose_folder", { current, title: tr("Verschieben nach …") });
      if (dir) await this.move(items.map((i) => i.id), dir);
    } catch (e) {
      this.#host.toast("error", trm(e));
    }
  }

  async move(ids: number[], dir: string) {
    const moved = (await invoke<Moved[]>("move_items", { ids, dir })) ?? [];
    const done = moved.find((m) => !m.error);
    if (done) rememberFolder(dir);
    const n = describeMoved(moved);
    const action = done && { label: tr("Ordner öffnen"), run: () => void this.#host.showInFolder(done.id) };
    if (n) this.#host.toast(n.kind, n.text, undefined, false, action);
    await this.#host.refresh();
  }

  async cancel(ids: number[]) {
    await invoke("cancel_move", { ids });
  }

  askRename(id: number) {
    const it = this.#host.items.find((i) => i.id === id);
    if (it && !this.isMissing(it) && !this.isMoving(id)) this.renaming = id;
  }

  /** Liefert den Grund, wenn es nicht geht. */
  async rename(id: number, name: string): Promise<string | null> {
    try {
      await invoke("rename_item", { id, name });
    } catch (e) {
      return trm(e);
    }
    await this.#host.refresh();
    return null;
  }
}
