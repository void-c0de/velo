// Zustand des LinkGrabbers: gefundene Links, Online-Pruefung, Auswahl, Umbenennungen.

import { report } from "./errors";
import { tr } from "./i18n.svelte";
import { invoke } from "@tauri-apps/api/core";
import { checkOrder, hidePages, onlyNew } from "./grabfilter";
import { LatestWriter } from "./latest";
import type { AddSummary } from "./notices";
import { rememberFolder, storedFolders } from "./space";
import type { Added, DiskSpace, Existing, GrabLink, GrabPackage, LinkCheck, LinkKind } from "./types";

export interface Row {
  link: GrabLink;
  check: LinkCheck | null;
  selected: boolean;
  /** von Hand gewaehlt: die Pruefung aendert die Auswahl nicht mehr */
  touched?: boolean;
  /** vom Nutzer geaenderter Dateiname */
  rename: string | null;
  /** Cookie/Referer der Quellseite oder des Hosters, gehen beim Laden mit */
  headers: [string, string][];
  /** Größe der Datei, die schon am Ziel liegt */
  exists?: number | null;
  /** Für diesen Eintrag gewählt, sonst gilt die Vorgabe */
  existing?: Existing | null;
}

/** Startet nur im Browser (JavaScript oder Captcha) */
export function viaBrowser(c: LinkCheck | null): boolean {
  return c?.status === "browser" || c?.status === "captcha";
}

export interface Pkg {
  name: string;
  rows: Row[];
  open: boolean;
}

const PARALLEL = 8;

class LinkGrabber {
  open = $state(false);
  pkgs = $state<Pkg[]>([]);
  kindFilter = $state<LinkKind | null>(null);
  folderPerPackage = $state(true);
  /** Auch normale Webseiten zeigen */
  showPages = $state(false);
  adding = $state(false);
  /** Schon abgearbeitete Links beim Hinzufuegen */
  addDone = $state(0);
  planStart = $state(false);
  startLocal = $state("");
  /** Vorgabe für schon vorhandene Dateien. „auto“: gleiche Größe überspringen, sonst entscheidet der Kern. */
  existing = $state<Existing | "auto">("auto");
  /** Ordner nur für diese Sammlung, null: der aus den Einstellungen */
  dir = $state<string | null>(null);
  folders = $state<string[]>([]);
  space = $state<DiskSpace | null>(null);
  #run = 0;
  #targets = new LatestWriter<void>(() => this.#findExisting());

  rows = $derived(this.pkgs.flatMap((p) => p.rows));
  selectedRows = $derived(this.rows.filter((r) => r.selected));
  checking = $derived(this.rows.filter((r) => !r.check).length);
  failedRows = $derived(this.rows.filter((r) => this.failed(r)));
  /** Ausgewählte, deren Datei es am Ziel schon gibt */
  conflicts = $derived(this.selectedRows.filter((r) => this.choice(r)).length);
  selectedSize = $derived(this.selectedRows.reduce((a, r) => a + (r.check?.size ?? 0), 0));
  /** So viel fehlt am gewählten Ort, sonst 0 */
  lacking = $derived(this.space?.free == null ? 0 : Math.max(0, this.selectedSize - this.space.free));
  #pages = $derived(this.rows.filter((r) => this.kindOf(r) === "page").length);
  hidesPages = $derived(hidePages(this.rows.map((r) => ({ kind: this.kindOf(r), done: !!r.check })), this.showPages));
  /** Ausgeblendete, schon gepruefte Webseiten */
  hiddenPages = $derived(this.hidesPages ? this.rows.filter((r) => r.check && this.kindOf(r) === "page").length : 0);
  shown = $derived(this.hidesPages ? this.rows.length - this.#pages : this.rows.length);
  kinds = $derived.by(() => {
    const c: Partial<Record<LinkKind, number>> = {};
    for (const r of this.rows) {
      const k = this.kindOf(r);
      if (k === "page" && this.hidesPages) continue;
      c[k] = (c[k] ?? 0) + 1;
    }
    return c;
  });

  /** Zeigt die Links. Ist der LinkGrabber schon offen, kommen sie dazu. */
  show(links: GrabLink[], packages: GrabPackage[], headers: [string, string][] = [], plan = false) {
    const run = ++this.#run;
    const append = this.open && !this.adding;
    if (!append) {
      this.pkgs = [];
      this.kindFilter = null;
      this.showPages = false;
      this.planStart = false;
      this.startLocal = "";
      this.existing = "auto";
      this.folders = storedFolders();
      void this.setDir(null);
    }
    if (plan) this.planStart = true;
    const fresh = onlyNew(links, packages, new Set(this.rows.map((r) => r.link.url)));
    this.pkgs.push(...fresh.map((p) => ({
      name: p.name,
      open: true,
      rows: p.links.map((link) => ({
        link,
        check: null,
        // Vorauswahl: nur was nach Datei aussieht; nach der Pruefung wird nachgeschaerft
        selected: link.kind === "direct",
        rename: null,
        headers,
      })),
    })));
    this.open = true;
    this.#check(this.rows.filter((r) => !r.check), run);
  }

  close() {
    this.open = false;
    this.#run++;
  }

  /** Noch einmal prüfen. Was gerade geprüft wird, kommt nicht doppelt dran. */
  recheck(rows: Row[]) {
    const todo = rows.filter((r) => r.check);
    for (const r of todo) r.check = null;
    this.#check(todo, this.#run);
  }

  async #check(rows: Row[], run: number) {
    const queue = checkOrder(rows.map((row) => ({ row, kind: row.link.kind, name: row.link.name })));
    const worker = async () => {
      while (queue.length && run === this.#run) {
        const { row } = queue.shift()!;
        let c: LinkCheck;
        try {
          c = await invoke<LinkCheck>("check_link", { url: row.link.url });
        } catch (e) {
          c = { url: row.link.url, kind: row.link.kind, status: "offline", size: null, filename: null, content_type: null, resumable: false, message: String(e) };
        }
        if (run !== this.#run) return;
        if (c.children?.length) {
          this.#expand(row, c);
        } else {
          row.check = c;
          // Nach der Pruefung: online + Datei/Torrent-Datei/aufgeloester Hoster = an, sonst aus
          if (!row.touched) row.selected = viaBrowser(c) || c.status === "online" && (c.kind === "direct" || c.kind === "torrent" || c.kind === "hoster");
        }
        void this.refreshTargets();
      }
    };
    await Promise.all(Array.from({ length: PARALLEL }, worker));
  }

  /** Hoster-Ordner/Liste: Zeile durch ihre Dateien ersetzen (eigenes Paket). */
  #expand(row: Row, c: LinkCheck) {
    const i = this.pkgs.findIndex((p) => p.rows.includes(row));
    if (i < 0) return;
    const rows: Row[] = c.children!.map((f) => ({
      link: { url: f.url, kind: "direct", host: row.link.host, name: f.filename },
      check: { url: f.url, kind: "direct", status: "online", size: f.size, filename: f.filename, content_type: null, resumable: true, message: null },
      selected: !c.optional,
      rename: null,
      headers: f.headers,
    }));
    const p = this.pkgs[i];
    if (p.rows.length === 1) {
      p.rows = rows;
      if (c.filename) p.name = c.filename;
    } else {
      p.rows = p.rows.filter((r) => r !== row);
      this.pkgs.splice(i + 1, 0, { name: c.filename ?? row.link.host, open: true, rows });
    }
  }

  kindOf(r: Row): LinkKind {
    return r.check?.kind ?? r.link.kind;
  }

  visible(p: Pkg): Row[] {
    return p.rows.filter((r) => {
      const k = this.kindOf(r);
      return !(k === "page" && this.hidesPages) && (!this.kindFilter || k === this.kindFilter);
    });
  }

  /** Offline, limitiert oder (noch) nicht unterstützt. Auswählen geht trotzdem. */
  failed(r: Row): boolean {
    return !!r.check && !viaBrowser(r.check) && r.check.status !== "online";
  }

  select(r: Row, on: boolean) {
    r.selected = on;
    r.touched = true;
  }

  toggleAll(on: boolean) {
    for (const p of this.pkgs) for (const r of this.visible(p)) this.select(r, on);
  }

  name(r: Row): string {
    return r.rename ?? r.check?.filename ?? r.link.name ?? r.link.url;
  }

  rename(r: Row, name: string) {
    const v = name.trim();
    r.rename = v && v !== (r.check?.filename ?? r.link.name) ? v : null;
    void this.refreshTargets();
  }

  setFolderPerPackage(on: boolean) {
    this.folderPerPackage = on;
    void this.refreshTargets();
  }

  /** Anderer Ordner für diese Sammlung */
  async setDir(dir: string | null) {
    this.dir = dir;
    this.space = null;
    if (dir) this.folders = rememberFolder(dir);
    void this.refreshTargets();
    try {
      const space = await invoke<DiskSpace | undefined>("disk_space", { dir });
      if (this.dir === dir) this.space = space ?? null;
    } catch {
      // Dann steht nur der Ordner da
    }
  }

  async chooseDir() {
    const dir = await invoke<string | null>("choose_folder", { current: this.dir ?? this.space?.dir ?? null, title: tr("Speichern in") });
    if (dir) await this.setDir(dir);
  }

  /** Neue Vorgabe für alle, einzeln Gewähltes fällt weg. */
  setExisting(to: Existing | "auto") {
    this.existing = to;
    for (const r of this.rows) r.existing = null;
  }

  /**
   * Was mit der schon vorhandenen Datei passiert. null: Das Ziel ist frei. „auto“: Der Kern setzt
   * Angefangenes fort, erkennt Geladenes und nimmt sonst einen freien Namen.
   */
  choice(r: Row): Existing | "auto" | null {
    if (r.exists == null) return null;
    const to = r.existing ?? this.existing;
    return to === "auto" && r.exists === r.check?.size ? "skip" : to;
  }

  #folder(p: Pkg): string | null {
    return this.folderPerPackage && p.rows.length > 1 ? p.name : null;
  }

  get #chosen() {
    return this.dir ? { dir: this.dir } : {};
  }

  /** Name, den Velo vorgibt. null: Der Server entscheidet beim Anlegen. */
  #filename(r: Row): string | null {
    // Über den Browser: bekannten Dateinamen mitgeben, sonst hieße der Eintrag nur "ab12"
    return r.rename ?? (viaBrowser(r.check) && /\.[a-z0-9]{2,5}$/i.test(r.link.name ?? "") ? r.link.name : null);
  }

  #target(r: Row): string | null {
    return this.#filename(r) ?? (viaBrowser(r.check) ? null : (r.check?.filename ?? null));
  }

  /** Sucht Dateien, die schon am Ziel liegen. Viele Aufrufe ergeben höchstens zwei Abfragen. */
  refreshTargets(): Promise<void> {
    // Ohne Antwort gilt alles als frei, dann entscheidet der Kern beim Anlegen
    return this.#targets.push().catch(() => {});
  }

  async #findExisting() {
    const asked = this.pkgs.flatMap((p) =>
      p.rows.flatMap((row) => {
        const filename = this.#target(row);
        if (!filename) row.exists = null;
        return filename ? [{ row, target: { folder: this.#folder(p), filename } }] : [];
      }),
    );
    if (!asked.length) return;
    const sizes = (await invoke<(number | null)[]>("existing_targets", { targets: asked.map((a) => a.target), ...this.#chosen })) ?? [];
    asked.forEach(({ row }, i) => (row.exists = sizes[i] ?? null));
  }

  /** Fuegt alle ausgewaehlten hinzu und zaehlt die Ergebnisse. */
  async addSelected(scheduledAt: number | null): Promise<AddSummary> {
    this.adding = true;
    this.addDone = 0;
    const sum: AddSummary = { new: 0, resumed: 0, already: 0, browser: 0, errors: [] };
    await this.refreshTargets();
    const replaced = new Set<string>();
    const jobs = this.pkgs.flatMap((p) =>
      p.rows
        .filter((r) => r.selected)
        .map((r) => {
          let existing = this.choice(r);
          if (existing === "replace") {
            // Die alte Datei ersetzt nur einer. Gleichnamige überschrieben sonst, was er gerade lädt
            const target = `${this.#folder(p) ?? ""}/${this.#target(r)}`.toLowerCase();
            if (replaced.has(target)) existing = "auto";
            replaced.add(target);
          }
          return {
            url: r.link.url,
            // Ersetzt wird nur die Datei, nach der gefragt wurde
            filename: existing === "replace" ? this.#target(r) : this.#filename(r),
            retryAt: r.check?.retry_at ?? null,
            browser: viaBrowser(r.check),
            headers: r.headers,
            folder: this.#folder(p),
            existing: existing === "auto" ? null : existing,
          };
        }),
    );
    for (const j of jobs) {
      if (j.existing === "skip") {
        sum.already++;
        this.addDone++;
        continue;
      }
      if (j.browser && scheduledAt !== null) {
        sum.errors.push(tr("{url}: startet nur im Browser und lässt sich deshalb nicht planen", { url: j.url }));
        continue;
      }
      try {
        const how = await invoke<Added | null>("add_url", { url: j.url, start: true, filename: j.filename, folder: j.folder, headers: j.headers, timing: { retryAt: j.retryAt, scheduledAt }, browser: j.browser, existing: j.existing, ...this.#chosen });
        sum[how ?? "browser"]++;
      } catch (e) {
        sum.errors.push(`${j.url}: ${report(e)}`);
      }
      this.addDone++;
    }
    this.adding = false;
    return sum;
  }
}

export const grabber = new LinkGrabber();
