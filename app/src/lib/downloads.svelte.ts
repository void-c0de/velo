// Zentraler Zustand der Oberfläche. Svelte-5-Runes: jede Zeile reagiert nur auf ihre
// eigenen Felder, darum bleiben 30 Updates/s auch bei hunderten Einträgen billig.

import { explain, report } from "./errors";
import { i18n, resolveLang, tr, trn, type Lang } from "./i18n.svelte";
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { SvelteSet } from "svelte/reactivity";
import { kindOf } from "./format";
import { reloadPlan, underway } from "./archive";
import { copyText } from "./clipboard";
import { Files } from "./files.svelte";
import { updates } from "./updates.svelte";
import { grabber } from "./linkgrabber.svelte";
import { rowToPick } from "./keys";
import { LatestWriter } from "./latest";
import { archiveKey, archiveParts, archivePick, archiveToOffer, canStartNow, isArchive, survivor, tally } from "./listactions";
import { matchesWords, nextSort, parseSort, queuePlaces, searchWords, type Sort, type SortKey } from "./listview";
import { emptyMenu, menuFor, type Entry } from "./menu";
import { capToasts, describeAdded, describeFailed, describeFinished, describeNotRemoved, type Notice } from "./notices";
import { applyMove, queueOrder, type Move, type Plan } from "./order";
import { arrange, indexPacks, loadingParts, parsePacks, planRowDrop, planRows, possibleMoves, toRows, type Pack, type PackIndex } from "./packs";
import { needsConfirm } from "./removal";
import { byClick, byKey, markOnly, markState, NONE, pick, trim, type Mods, type Selection } from "./selection";
import type { Added, ArchiveJob, BrowserJob, Duplicate, FileMode, Filter, GrabLink, GrabPackage, Item, NetStatus, PartProblem, Pending, Removed, SegView, Settings, Tick, ToastAction } from "./types";

export interface Live {
  speed: number;
  connections: number;
  segments: SegView[];
  /** Speed-Verlauf (5 Werte/s, letzte 60 s) für den Graphen. */
  history: number[];
}

/** Offene Rückfrage vor dem Entfernen */
export interface Removal {
  ids: number[];
  /** auch fertige Dateien löschen */
  files: boolean;
  /** danach den nächsten Eintrag auswählen */
  follow: boolean;
}

/** Offenes Kontextmenü. Der Inhalt steht fest, damit sich unter der Maus nichts ändert. */
export interface OpenMenu {
  x: number;
  y: number;
  /** worauf es wirkt, leer auf der leeren Fläche */
  ids: number[];
  entries: Entry[][];
  /** Liste beim Öffnen: solange ordnet sie sich nicht um */
  order: number[];
}

/** Zeile (Eintrag oder Paket), die den Fokus bekommt. `still`: ohne zu ihr zu rollen. */
export interface Reveal {
  id: number;
  still?: boolean;
}

export interface Toast extends Notice {
  id: number;
  action?: ToastAction;
}

const HISTORY = 300;
const MAX_TOASTS = 4;
/** So lange zeigt eine Zeile höchstens „Wird gestartet …“, danach wieder den echten Stand */
const START_HINT_MS = 20_000;
const SORT_KEY = "velo.sort";
const PACKS_KEY = "velo.packs";
/** Ab dann sagt ein Hinweis, dass ein Befehl noch läuft */
const SLOW_MS = 5000;
/** Antwortet die Liste so lange nicht, gilt die Abfrage als gescheitert */
const LIST_TIMEOUT_MS = 10_000;

class Downloads {
  /** Verschieben, Umbenennen, fehlende Dateien */
  readonly files = new Files(this);
  items = $state<Item[]>([]);
  live = $state<Record<number, Live>>({});
  filter = $state<Filter>("all");
  #current = $state<number | null>(null);
  /** Markierte Einträge, die aktuelle Zeile ist immer dabei. Ändert nur `#select`. */
  readonly marked = new SvelteSet<number>();
  /** Diese Zeile ins Bild holen. Jede Bedienung setzt ein neues Objekt, Kürzen keins. */
  reveal = $state.raw<Reveal | null>(null);
  query = $state("");
  sort = $state<Sort>(storedSort());
  /** Mehrteilige Archive als eine Zeile zeigen */
  grouping = $state(storedPacks().on);
  /** Schlüssel der aufgeklappten Pakete */
  #open = $state.raw<ReadonlySet<string>>(new Set(storedPacks().open));
  /** Uhrzeit in Sekunden für Termine und „heute“, wird mit dem Netzstatus aufgefrischt */
  clock = $state(Date.now() / 1000);
  removal = $state<Removal | null>(null);
  /** Offene Rückfrage vor „Neu laden“ */
  reloadAsk = $state<number[] | null>(null);
  /** Schon geladene Dateien, zu denen Velo nachfragt */
  duplicates = $state<Duplicate[]>([]);
  menu = $state.raw<OpenMenu | null>(null);
  /** Zeilen, die gerade gezogen werden, und die Liste beim Anfassen: solange ordnet sie sich nicht um */
  drag = $state.raw<{ ids: ReadonlySet<number>; order: number[] } | null>(null);
  totalSpeed = $state(0);
  totalHistory = $state<number[]>([]);
  toasts = $state<Toast[]>([]);
  settings = $state<Settings | null>(null);
  /** Tempolimit in Bytes/s, 0 = unbegrenzt */
  limit = $derived(this.settings?.limit_bps ?? 0);
  net = $state<NetStatus>({ interface: null, ip: null, blocked: false });
  settingsOpen = $state(false);
  /** Links, die gerade über den Browser geholt werden */
  browserJobs = $state<BrowserJob[]>([]);
  /** Archive, die Velo entpackt oder anbietet */
  archiveJobs = $state<ArchiveJob[]>([]);
  /** Aufträge, bei denen „Abbrechen“ schon geklickt ist */
  stopping = $state<number[]>([]);
  /** Offenes Archiv-Fenster. `test`: gleich prüfen, statt auf „Entpacken“ zu warten */
  archiveOffers = $state<(Pick<Item, "id" | "filename"> & { test?: boolean })[]>([]);
  /** Befehle, die noch laufen: Knöpfe gesperrt, Zeile zeigt die Reaktion */
  pending = $state<Record<number, Pending>>({});
  /** Gestartet, aber noch nicht am Laden (Adresse wird aufgelöst) */
  starting = $state<Record<number, boolean>>({});
  /** Laufender Befehl der Aktionsleiste */
  bulk = $state<"pause" | "resume" | "clear" | null>(null);

  /** Anzahl empfangener Live-Pakete (fuer die Leistungsanzeige, nicht reaktiv). */
  tickCount = 0;
  #byId = new Map<number, Item>();
  #tickCount = 0;
  /** Beginn eines Bereichs mit Umschalt */
  #anchor: number | null = null;
  /** Was beim letzten Kürzen der Auswahl zu sehen war */
  #shown: number[] = [];
  /** Zeilennummern der Pakete: negativ und für die ganze Sitzung gleich */
  #packIds = new Map<string, number>();
  #toastId = 0;
  #toastTimers = new Map<number, ReturnType<typeof setTimeout>>();
  /** Hinweise, die mitzählen statt sich zu stapeln */
  #groups = new Map<string, { id: number; list: unknown[] }>();
  /** Entfernt, das Backend weiß es aber vielleicht noch nicht */
  #removing = new Set<number>();
  /** Umordnen: noch nicht abgeschickt. Es läuft immer nur ein Befehl. */
  #moves: Plan[] = [];
  #moving = false;
  #moveRev = 0;
  #settingsRev = 0;
  #lang: Lang | null = null;
  #reloader = new LatestWriter<void>(() => this.#load());
  #settingsWriter = new LatestWriter<{ settings: Settings; rev: number }>((v) => this.#writeSettings(v));

  /** Hängt nur an Namen und Ordnern, nicht an Bytes oder Zuständen */
  packIndex: PackIndex = $derived(this.grouping ? indexPacks(this.items, (key) => this.#packId(key)) : new Map());

  /** Pakete, in denen noch etwas fehlt. Zählt alle Teile, auch ausgeblendete. */
  unfinishedPacks: ReadonlySet<number> = $derived.by(() => {
    const index = this.packIndex;
    return new Set(this.items.flatMap((i) => (i.state === "done" ? [] : (index.get(i.id)?.id ?? []))));
  });

  /** Alle Einträge, die Filter und Suche durchlassen, auch Teile zugeklappter Pakete */
  visible = $derived.by(() => {
    const fixed = this.menu?.order ?? this.drag?.order;
    if (fixed) {
      const byId = new Map(this.items.map((i) => [i.id, i]));
      return fixed.map((id) => byId.get(id)).filter((i) => !!i);
    }
    const words = searchWords(this.query);
    const index = this.packIndex;
    return arrange(this.items.filter((it) => matches(it, this.filter) && matchesWords(it, words, index.get(it.id)?.name)), this.sort, index);
  });

  /** Was die Liste untereinander zeigt: Einträge und Pakete */
  rows = $derived(toRows(this.visible, this.packIndex, this.#open));
  #rowIds = $derived(this.rows.map((r) => r.id));
  #packs = $derived(new Map(this.rows.flatMap((r) => (r.pack ? [[r.id, r.pack] as const] : []))));

  /** Filter oder Suche aktiv: auch die Aktionen für die ganze Liste treffen nur das Sichtbare */
  scoped = $derived(this.filter !== "all" || searchWords(this.query).length > 0);
  listed = $derived(this.scoped ? this.visible : this.items);

  /** „Platz n“ für die ganze Liste, unabhängig von Filter und Sortierung */
  places = $derived.by(() => queuePlaces(this.items, this.clock));

  /** Einträge der offenen Rückfrage mit ihrem aktuellen Stand */
  removalItems = $derived.by(() => {
    const ids = new Set(this.removal?.ids);
    return ids.size ? this.items.filter((i) => ids.has(i.id)) : [];
  });

  counts = $derived.by(() => {
    const c: Record<string, number> = {};
    for (const it of this.items) {
      for (const f of FILTERS) if (matches(it, f)) c[f] = (c[f] ?? 0) + 1;
    }
    return c;
  });

  selectedItem = $derived(this.items.find((i) => i.id === this.selected) ?? null);

  /** Worauf Aktionen wirken: markiert und zu sehen */
  markedItems = $derived(this.marked.size ? this.visible.filter((i) => this.marked.has(i.id)) : []);

  /** Mehrere markiert: Aktionsleiste und Detailfeld zeigen die Auswahl */
  multi = $derived(this.markedItems.length > 1);

  /** Paket, dessen sichtbare Teile genau die Auswahl sind. Ein einzeln gewählter Teil zählt nicht. */
  markedPack = $derived.by((): Pack | null => {
    const [first] = this.markedItems;
    const info = first && this.packIndex.get(first.id);
    const pack = info && this.#packs.get(info.id);
    if (!pack || (!this.multi && (this.selected ?? 0) > 0)) return null;
    return pack.parts.length === this.markedItems.length && this.markState(pack.id) === "all" ? pack : null;
  });

  /** Aktuelle Zeile, bei einem Paket negativ. Setzen wählt nur diese aus. */
  get selected(): number | null {
    return this.#current;
  }
  set selected(id: number | null) {
    this.#select(id === null ? NONE : pick(id, this.#parts), id === null ? null : { id });
  }

  async init() {
    await this.reload();
    this.#adopt(await invoke<Settings>("get_settings"));
    await this.#pollNet();
    setInterval(() => this.#pollNet().catch((e) => this.#listError(e)), 1500);
    const ch = new Channel<Tick[]>();
    ch.onmessage = (ticks) => this.#apply(ticks);
    await invoke("subscribe", { onTick: ch });
    // Browser-Erweiterung: Link-Sammlungen abholen (auch die, die vor dem Laden kamen)
    await listen("velo://grab", () => this.#takePending());
    await listen<[string, Added]>("velo://added", (e) => {
      const [name, how] = e.payload;
      this.#announce<{ name: string; how: Added }>("browser", { name, how }, (list) => describeAdded(list, true));
      void this.refresh();
    });
    await listen<Duplicate>("velo://already", (e) => {
      if (!this.duplicates.some((d) => d.id === e.payload.id)) this.duplicates.push(e.payload);
    });
    await listen<Notice>("velo://notice", (e) => void this.toast(e.payload.kind, (e.payload.kind === "error" ? report : explain)(e.payload.text)));
    await listen<BrowserJob[]>("velo://browser-jobs", (e) => {
      this.browserJobs = e.payload;
      // Wer auf den Browser wartet, hat vielleicht eine neue Meldung
      void this.refresh();
    });
    this.browserJobs = await invoke<BrowserJob[]>("browser_jobs");
    await listen<ArchiveJob[]>("velo://archives", (e) => this.#showArchives(e.payload));
    this.archiveJobs = await invoke<ArchiveJob[]>("archive_jobs");
    await this.files.init();
    await listen("velo://clicknload", () => this.#takeClicknLoad());
    await this.#takePending();
    await this.#takeClicknLoad();
    updates.start((version) => this.toast("info", tr("Velo {version} ist verfügbar. Öffne Einstellungen → Updates.", { version })));
    // Wenn nichts läuft, kommen keine Ticks: Gesamtspeed trotzdem auf 0 fallen lassen
    setInterval(() => {
      if (!this.items.some((i) => i.state === "running")) this.#pushTotal(0);
    }, 200);
  }

  async #takeClicknLoad() {
    try {
      const batches = await invoke<{ links: GrabLink[]; packages: GrabPackage[] }[]>("take_clicknload");
      const links: GrabLink[] = [];
      const packages: GrabPackage[] = [];
      for (const batch of batches) {
        const offset = links.length;
        links.push(...batch.links);
        packages.push(...batch.packages.map((p) => ({ ...p, members: p.members.map((i) => i + offset) })));
      }
      if (!links.length) return;
      const hosts = [...new Set(links.map((link) => link.host))].slice(0, 5).join(", ");
      if (window.confirm(`${trn(links.length, "Click’n’Load: {n} Link im LinkGrabber prüfen?", "Click’n’Load: {n} Links im LinkGrabber prüfen?")}\n${hosts}`)) {
        grabber.show(links, packages);
      }
    } catch (e) {
      this.toast("error", `Click’n’Load: ${report(e)}`);
    }
  }

  async #takePending() {
    const list = await invoke<{ links: GrabLink[]; packages: GrabPackage[]; headers: [string, string][] }[]>("take_pending");
    // Mehrere Sammlungen kurz hintereinander: jede kommt mit ihren eigenen Headern dazu
    for (const g of list) grabber.show(g.links, g.packages, g.headers);
  }

  /** Liste neu holen. Viele Aufrufe auf einmal ergeben höchstens zwei Abfragen. */
  reload(): Promise<void> {
    return this.#reloader.push();
  }

  /** Wie `reload`, ein Fehler wird gemeldet */
  async refresh() {
    await this.reload().catch((e) => this.#listError(e));
  }

  /** Beim ständigen Nachfragen käme derselbe Fehler sonst immer wieder dazu */
  #listError(e: unknown) {
    this.#announce("list", null, () => ({ kind: "error", text: report(e) }));
  }

  async #load() {
    const rev = this.#moveRev;
    const list = (await within(LIST_TIMEOUT_MS, invoke<Item[]>("list"), tr("Die Liste antwortet nicht"))).filter((i) => !this.#removing.has(i.id));
    // Wird gerade umgeordnet, kennt diese Liste die neuen Plätze vielleicht noch nicht
    const moved = this.#moving || rev !== this.#moveRev;
    // vorhandene Objekte wiederverwenden, damit Animationen/Zustand der Zeilen erhalten bleiben
    const packs = new Set([...this.packIndex.values()].map((p) => p.key));
    const next: Item[] = list.map((fresh) => {
      const old = this.#byId.get(fresh.id);
      if (old) {
        if (old.path !== fresh.path || old.filename !== fresh.filename) this.#followPack(old, fresh, packs);
        // Während des Ladens ist die Datenbank älter als der letzte Tick, ohne Range steht dort 0
        const live = old.state === "running" && fresh.state === "running";
        Object.assign(old, fresh, moved && { position: old.position }, live && { done: old.done, size: old.size ?? fresh.size });
        return old;
      }
      return fresh;
    });
    this.items = next;
    this.#byId = new Map(this.items.map((i) => [i.id, i]));
    this.#checkMenu();
    this.archiveOffers = this.archiveOffers.filter((o) => this.#byId.has(o.id));
    for (const id of Object.keys(this.starting).map(Number)) {
      if (this.#byId.get(id)?.state !== "queued") delete this.starting[id];
    }
  }

  #apply(ticks: Tick[]) {
    this.tickCount++;
    let total = 0;
    let stateChanged = false;
    const unknown: Tick[] = [];
    for (const t of ticks) {
      if (this.#removing.has(t.id)) continue;
      const it = this.#byId.get(t.id);
      if (!it) {
        unknown.push(t);
        stateChanged = true;
        continue;
      }
      it.done = t.done;
      if (t.total != null) it.size = t.total;
      if (it.state !== t.state) {
        it.state = t.state;
        // Bis die frische Liste da ist, sonst springt die Zeile erst ans Ende
        if (t.state === "done") it.finished_at = Date.now() / 1000;
        stateChanged = true;
      }
      this.#ended(it, t);
      if (t.error) it.error = t.error;
      let l = this.live[t.id];
      if (!l) {
        this.live[t.id] = { speed: 0, connections: 0, segments: [], history: [] };
        l = this.live[t.id];
      }
      l.speed = t.speed;
      l.connections = t.connections;
      if (t.segments) {
        l.segments = t.segments;
        l.history.push(t.speed);
        if (l.history.length > HISTORY) l.history.shift();
      }
      total += t.speed;
    }
    this.totalSpeed = total;
    if (++this.#tickCount % 6 === 0) this.#pushTotal(total);
    if (stateChanged) {
      this.refresh().then(() => {
        for (const t of unknown) {
          const item = this.#byId.get(t.id);
          if (item) this.#ended(item, t);
        }
      });
    }
  }

  /** Das Ende eines Downloads meldet das Backend genau einmal. */
  #ended(it: Item, t: Tick) {
    if (t.state === "done") {
      this.files.missing.delete(it.id);
      this.#announce("done", it.filename, describeFinished);
    } else if (t.state === "failed") {
      this.#announce("failed", { name: it.filename, error: t.error ?? tr("Fehler") }, describeFailed);
    }
  }

  async #pollNet() {
    this.clock = Date.now() / 1000;
    const n = await invoke<NetStatus>("net_status");
    const was = this.net.blocked;
    this.net = n;
    if (n.blocked && !was) this.toast("error", tr("Kill-Switch: „{name}“ nicht verbunden, Downloads gestoppt", { name: n.interface ?? "" }));
    if (!n.blocked && was) this.toast("success", tr("„{name}“ wieder da, Downloads laufen weiter", { name: n.interface ?? tr("Netzwerk") }));
    if (n.blocked !== was || this.items.some((item) =>
      item.state === "queued" || (item.state === "running" && item.pause_at != null)
    )) {
      await this.reload();
    }
  }

  /** Einstellungen übernehmen. Die Sprache gilt sofort, auch für Tray und Ordnerauswahl. */
  #adopt(settings: Settings) {
    this.settings = settings;
    const lang = resolveLang(settings.language, globalThis.navigator?.language ?? "de");
    if (lang === this.#lang) return;
    this.#lang = i18n.lang = lang;
    if (typeof document !== "undefined") document.documentElement.lang = lang;
    void Promise.resolve(invoke("set_language", { lang })).catch(() => {});
  }

  /** Zeigt einen neuen Wert an, ohne ihn zu speichern (Regler wird noch gezogen). */
  previewSettings(patch: Partial<Settings>) {
    if (!this.settings) return;
    this.#adopt({ ...this.settings, ...patch });
    this.#settingsRev++;
  }

  /** Speichert Einstellungen sofort (Effekt wird live angewendet). Der letzte Stand gewinnt. */
  async saveSettings(patch: Partial<Settings>) {
    this.previewSettings(patch);
    if (!this.settings) return;
    await this.#settingsWriter.push({ settings: { ...this.settings }, rev: this.#settingsRev });
    await this.reload();
  }

  async #writeSettings({ settings, rev }: { settings: Settings; rev: number }) {
    try {
      this.net = await invoke<NetStatus>("set_settings", { settings });
    } catch (e) {
      this.toast("error", report(e));
      const real = await invoke<Settings>("get_settings");
      // Inzwischen weitergestellt? Dann folgt der nächste Versuch
      if (rev === this.#settingsRev) this.#adopt(real);
    }
  }

  async setDownloadDir(dir: string) {
    if (dir === this.settings?.download_dir) return;
    await this.saveSettings({ download_dir: dir });
    if (this.settings?.download_dir === dir) this.toast("success", tr("Neue Downloads landen in {dir}", { dir }));
  }

  async chooseDownloadDir() {
    try {
      const dir = await invoke<string | null>("choose_folder", { current: this.settings?.download_dir ?? null });
      if (dir) await this.setDownloadDir(dir);
    } catch (e) {
      this.toast("error", report(e));
    }
  }

  #pushTotal(v: number) {
    this.totalSpeed = v;
    this.totalHistory.push(v);
    if (this.totalHistory.length > HISTORY) this.totalHistory.shift();
  }

  /**
   * `replace`: dieser Hinweis bekommt den neuen Text, statt dass einer dazukommt.
   * `stays`: bleibt stehen, bis `#dismiss` ihn wegnimmt.
   */
  toast(kind: Toast["kind"], text: string, replace?: number, stays = false, action?: ToastAction): number {
    const old = this.toasts.find((t) => t.id === replace);
    const id = old?.id ?? ++this.#toastId;
    if (old) Object.assign(old, { kind, text, action });
    else this.toasts = capToasts([...this.toasts, { id, kind, text, action }], MAX_TOASTS);
    clearTimeout(this.#toastTimers.get(id));
    if (!stays) this.#toastTimers.set(id, setTimeout(() => this.#dismiss(id), kind === "error" || action ? 7000 : 3500));
    return id;
  }

  #dismiss(id: number) {
    clearTimeout(this.#toastTimers.get(id));
    this.#toastTimers.delete(id);
    this.toasts = this.toasts.filter((t) => t.id !== id);
  }

  /** Dauert der Befehl lange, steht bis zur Antwort `text` da. */
  async #patient<T>(text: string, command: Promise<T>): Promise<T> {
    let hint: number | undefined;
    const timer = setTimeout(() => (hint = this.toast("info", text, undefined, true)), SLOW_MS);
    try {
      return await command;
    } finally {
      clearTimeout(timer);
      if (hint !== undefined) this.#dismiss(hint);
    }
  }

  /** Läuft schon eine Sammelaktion? Dann sagt ein Hinweis, warum nichts passiert. */
  #isBusy(): boolean {
    if (this.bulk) this.#announce("busy", null, () => ({ kind: "info", text: tr("Vorherige Aktion läuft noch") }));
    return this.bulk !== null;
  }

  /** Solange der Hinweis einer Gruppe noch zu sehen ist, zählt er mit. */
  #announce<T>(group: string, entry: T, describe: (list: T[]) => Notice | null) {
    const open = this.#groups.get(group);
    const visible = !!open && this.toasts.some((t) => t.id === open.id);
    const list = visible ? (open.list as T[]) : [];
    list.push(entry);
    const n = describe(list);
    if (n) this.#groups.set(group, { id: this.toast(n.kind, n.text, visible ? open.id : undefined), list });
  }

  /**
   * Links aus Text/HTML erkennen. Ein einzelner Datei-Link startet sofort, alles andere
   * (mehrere Links, Videos, Hoster, Seiten) geht in den LinkGrabber. Liefert die Anzahl Links.
   */
  async addFromText(text: string, html?: string, plan = false): Promise<number> {
    const g = await invoke<{ links: GrabLink[]; packages: GrabPackage[] }>("grab_links", { text, html: html ?? null, base: null });
    if (g.links.length === 0) {
      this.toast("info", tr("Keine Links gefunden"));
      return 0;
    }
    if (!plan && g.links.length === 1 && g.links[0].kind === "direct") {
      const { url, name } = g.links[0];
      let how: Added | null;
      try {
        how = await invoke<Added | null>("add_url", { url, start: true });
      } catch (e) {
        this.toast("error", `${shorten(url)}: ${report(e)}`);
        return 0;
      }
      if (!how) {
        this.toast("info", tr("Datei kommt über deinen Browser"));
        return 1;
      }
      await this.reload();
      const known = this.items.find((i) => i.url === url)?.filename ?? name ?? shorten(url);
      this.#announce<{ name: string; how: Added }>("added", { name: known, how }, (list) => describeAdded(list));
      return 1;
    }
    grabber.show(g.links, g.packages, [], plan);
    return g.links.length;
  }

  canExtract(item: Item): boolean {
    return item.state === "done" && isArchive(item.filename);
  }

  /** Offener Auftrag für das Archiv, zu dem dieser Eintrag gehört. Er trägt die Nummer von Teil 1. */
  archiveJob(item: Item): ArchiveJob | undefined {
    const ids = new Set([item.id, ...archiveParts(item, this.items).map((i) => i.id)]);
    return this.archiveJobs.find((j) => j.status !== "done" && ids.has(j.id));
  }

  #showArchives(jobs: ArchiveJob[]) {
    const old = new Map(this.archiveJobs.map((j) => [j.key, j.status]));
    const now = new Map(jobs.map((j) => [j.key, j.status]));
    this.archiveJobs = jobs;
    this.stopping = this.stopping.filter((key) => now.get(key) === "running");
    // Beim Aufräumen verschwinden Einträge, ohne dass ein Tick kommt. War es zu kurz, um es zu
    // sehen, steht der Auftrag gleich auf „done“.
    const cleaned = [...old].some(([key, s]) => s === "cleaning" && now.get(key) !== s);
    if (cleaned || jobs.some((j) => j.status === "done" && old.get(j.key) !== "done")) void this.refresh().then(() => this.trimSelection());
  }

  /** `null`: alle Angebote */
  async startArchives(keys: number[] | null) {
    await this.#call("start_archives", { keys }, false);
  }

  /** Blendet aus oder bricht ab. `null`: alles, was weder läuft noch wartet */
  async dismissArchives(keys: number[] | null) {
    const running = this.archiveJobs.filter((j) => j.status === "running" && keys?.includes(j.key)).map((j) => j.key);
    this.stopping = [...this.stopping, ...running];
    if (!(await this.#call("dismiss_archives", { keys }, false))) this.stopping = this.stopping.filter((key) => !running.includes(key));
  }

  /** „Eingeben“ und „Ansehen“ */
  openArchiveJob(job: ArchiveJob) {
    const item = this.#byId.get(job.id);
    if (!item) return;
    if (this.canExtract(item)) this.offerArchive(item);
    else this.toast("info", explain("Das Archiv wird erst nach Abschluss des Downloads entpackt."));
  }

  /** Öffnet das Fenster, immer nur auf Klick. Ist das Archiv schon dran, sagt das ein Hinweis. */
  offerArchive(item: Item, test = false) {
    const job = this.archiveJob(item);
    if (job && underway(job)) {
      this.#announce("unpacking", null, () => ({ kind: "info", text: tr("Wird schon entpackt: {name}", { name: job.name }) }));
      return;
    }
    if (this.canExtract(item) && !this.archiveOffers.some((offer) => offer.id === item.id)) {
      this.archiveOffers.push({ id: item.id, filename: item.filename, test });
    }
  }

  /** Genau diese Archivteile neu laden. Sind alle da, macht die Warteschlange weiter. */
  async reloadParts(problems: PartProblem[]) {
    const { again, resume } = reloadPlan(problems);
    if (again.length) await this.#call("redownload_items", { ids: again }, false);
    if (resume.length) await this.#call("resume_items", { ids: resume }, false);
    await this.refresh();
  }

  /** „Entpacken …“ für einen Eintrag oder alle Teile eines Archivs: Das Fenster zeigt Teil 1. */
  openArchive(ids: number[]) {
    const first = this.items.find((i) => i.id === ids[0]);
    const archive = first && (archiveToOffer(first, this.items) ?? (ids.length === 1 ? first : null));
    if (archive) this.offerArchive(archive);
  }

  dismissArchive(id: number) {
    this.archiveOffers = this.archiveOffers.filter((offer) => offer.id !== id);
  }

  async schedule(id: number, scheduledAt: number | null) {
    await this.#call("schedule_download", { id, scheduledAt });
  }

  async schedulePause(id: number, pauseAt: number | null) {
    await this.#call("schedule_download_pause", { id, pauseAt });
  }

  /** Was ein Klick gerade auslöst, sonst null */
  reaction(id: number): string | null {
    if (this.pending[id] === "pause") return tr("Wird pausiert …");
    const moving = this.files.text(id);
    if (moving) return moving;
    if (this.pending[id] === "start" || this.starting[id]) return tr("Wird gestartet …");
    return null;
  }

  async pause(id: number) {
    if (this.pending[id]) return;
    this.pending[id] = "pause";
    delete this.starting[id];
    await this.#call("pause", { id });
    delete this.pending[id];
  }

  /** Startet sofort. Sind alle Plätze belegt, macht der zuletzt gestartete Platz. */
  async resume(id: number) {
    if (this.pending[id]) return;
    this.pending[id] = "start";
    await this.#start(id);
    delete this.pending[id];
  }

  /** Wie `resume`, ein eigener Starttermin fällt dabei weg. */
  async startNow(id: number) {
    if (this.pending[id]) return;
    this.pending[id] = "start";
    const planned = (this.#byId.get(id)?.scheduled_at ?? 0) > Date.now() / 1000;
    if (!planned || (await this.#call("schedule_download", { id, scheduledAt: null }, false))) await this.#start(id);
    delete this.pending[id];
  }

  async #start(id: number) {
    if (await this.#call("resume", { id })) this.#hintStart(id);
  }

  /** „Wird gestartet …“, bis der Download wirklich lädt */
  #hintStart(id: number) {
    const it = this.#byId.get(id);
    const now = Date.now() / 1000;
    if (!it || !canStartNow(it, now) || (it.scheduled_at ?? 0) > now) return;
    this.starting[id] = true;
    setTimeout(() => delete this.starting[id], START_HINT_MS);
  }

  sortBy(key: SortKey) {
    this.sort = nextSort(this.sort, key);
    remember(SORT_KEY, this.sort);
  }

  // ---- Pakete ----

  #packId(key: string): number {
    let id = this.#packIds.get(key);
    if (id === undefined) this.#packIds.set(key, (id = -this.#packIds.size - 1));
    return id;
  }

  /** Einträge einer Zeile, bei einem Paket nur die sichtbaren Teile */
  #parts = (row: number): readonly number[] => (row < 0 ? (this.#packs.get(row)?.parts.map((i) => i.id) ?? []) : [row]);

  /** Sind die Einträge dieser Zeile markiert? */
  markState(row: number): "all" | "some" | "none" {
    return markState(this.marked, this.#parts(row));
  }

  /** Klappt das Paket auf oder zu. */
  toggleFold(row: number) {
    const pack = this.#packs.get(row);
    if (!pack) return;
    // Was es nicht mehr gibt, muss niemand behalten
    const known = new Set([...this.packIndex.values()].map((p) => p.key));
    const open = new Set([...this.#open].filter((key) => known.has(key)));
    if (!open.delete(pack.key)) open.add(pack.key);
    this.#open = open;
    this.#keepPacks();
  }

  /**
   * Ein Teil ist in einen anderen Ordner umgezogen: War sein Paket aufgeklappt, ist es das neue
   * auch. `known`: Pakete, die es schon gab. Sie behalten ihren Zustand.
   */
  #followPack(old: Item, fresh: Item, known: ReadonlySet<string>) {
    const from = archiveKey(old)?.key, to = archiveKey(fresh)?.key;
    if (!from || !to || from === to || !this.#open.has(from) || this.#open.has(to) || known.has(to)) return;
    this.#open = new Set([...this.#open, to]);
    this.#savePacks();
  }

  /** Pfeil rechts und links. Auf einem Teil klappt „close“ sein Paket zu. Liefert, ob sich etwas ändert. */
  fold(to: "open" | "close", row: number | null = this.selected): boolean {
    const at = this.rows.find((r) => r.id === row);
    if (!at) return false;
    if (at.pack) {
      if (at.open === (to === "open")) return false;
      this.toggleFold(at.id);
      return true;
    }
    const pack = at.child && to === "close" ? this.packIndex.get(at.id) : null;
    if (!pack) return false;
    this.toggleFold(pack.id);
    this.selected = pack.id;
    return true;
  }

  /** „Archive zusammenfassen“ an oder aus */
  toggleGrouping() {
    this.grouping = !this.grouping;
    this.#keepPacks();
  }

  #savePacks() {
    remember(PACKS_KEY, { on: this.grouping, open: [...this.#open] });
  }

  #keepPacks() {
    this.#savePacks();
    this.trimSelection();
  }

  /**
   * Einträge entfernen, mit `files` auch fertige Dateien löschen. Fragt, sobald dabei Daten
   * verloren gehen, sonst geht es sofort los.
   */
  requestRemoval(ids: number[], { files = false, follow = false } = {}) {
    const wanted = new Set(ids);
    const items = this.items.filter((i) => wanted.has(i.id));
    if (!items.length) return;
    const known = items.map((i) => i.id);
    if (files || needsConfirm(items)) this.removal = { ids: known, files, follow };
    else void this.removeItems(known, "keep", follow);
  }

  /** „Trotzdem neu laden“: mit dem gerade hinzugefügten, frischen Link. */
  async redownload(ids: number[]) {
    if (!ids.length) return;
    await this.#call("redownload_items", { ids }, false);
    await this.refresh();
  }

  /** Von vorn laden. Fragt nur, wenn dabei schon Geladenes verloren geht. */
  requestReload(ids: number[]) {
    const items = this.items.filter((i) => ids.includes(i.id));
    const known = items.map((i) => i.id);
    if (needsConfirm(items)) this.reloadAsk = known;
    else void this.reloadItems(known);
  }

  confirmReload() {
    const ids = this.reloadAsk;
    this.reloadAsk = null;
    if (ids) void this.reloadItems(ids);
  }

  /**
   * Lädt in jedem Zustand von vorn. Die alte Datei bleibt liegen, bis die neue vollständig ist.
   * Kam der Download über den Browser, holt der auch den neuen Link.
   */
  async reloadItems(ids: number[]) {
    const todo = ids.filter((id) => this.#byId.has(id) && !this.pending[id]);
    if (!todo.length) return;
    for (const id of todo) {
      this.pending[id] = "start";
      delete this.starting[id];
      this.dismissArchive(id);
    }
    try {
      const n = await this.#patient(tr("Neu laden dauert noch …"), invoke<number>("reload_items", { ids: todo }));
      if (n) this.toast("info", trn(n, "Datei kommt über deinen Browser", "{n} Dateien kommen über deinen Browser"));
    } catch (e) {
      this.toast("error", report(e));
    }
    await this.refresh();
    for (const id of todo) {
      delete this.pending[id];
      // Verlauf und Segmente gehören zum alten Anlauf
      if (this.#byId.get(id)?.state === "queued") delete this.live[id];
    }
    if (todo.length === 1) this.#hintStart(todo[0]);
  }

  /** Antwort auf die Rückfrage. `permanent`: am Papierkorb vorbei. */
  confirmRemoval(permanent = false) {
    const r = this.removal;
    if (!r) return;
    this.removal = null;
    void this.removeItems(r.ids, !r.files ? "keep" : permanent ? "delete" : "trash", r.follow);
  }

  /** Verschwindet sofort aus der Liste. Was nicht klappt, kommt mit dem Grund zurück. */
  async removeItems(ids: number[], files: FileMode, follow = false) {
    const todo = ids.filter((id) => this.#byId.has(id) && !this.#removing.has(id));
    if (!todo.length) return;
    const names = new Map(todo.map((id) => [id, this.#byId.get(id)?.filename]));
    const gone = new Set(todo);
    const left = (row: number) => this.#parts(row).filter((id) => !gone.has(id));
    const next = follow ? survivor(this.#rowIds, this.selected, new Set(this.#rowIds.filter((row) => !left(row).length))) : null;
    const [rest] = next === null ? [] : left(next);
    this.#drop(todo);
    // Bleibt von einem Paket nur ein Teil, ist er wieder eine gewöhnliche Zeile
    if (follow) this.selected = next === null || this.#rowIds.includes(next) ? next : (rest ?? null);
    let back: number[] = [];
    try {
      const text = tr(files === "keep" ? "Entfernen dauert noch …" : "Löschen dauert noch …");
      const { failed } = await this.#patient(text, invoke<Removed>("remove_items", { ids: todo, files }));
      back = failed.map((f) => f.id);
      if (failed.length) {
        const n = describeNotRemoved(failed.map((f) => ({ name: names.get(f.id) ?? tr("Eintrag {id}", { id: f.id }), reason: f.reason })));
        this.toast(n.kind, n.text);
      }
    } catch (e) {
      back = todo;
      this.toast("error", report(e));
    }
    await this.#finishRemoval(todo, back);
  }

  /**
   * Nur fertige oder alle Einträge entfernen. Fertige Dateien bleiben immer auf der Platte,
   * Angefangenes geht mit: ohne Eintrag kann es niemand fortsetzen. Trifft genau, was die
   * Liste zeigt, nie etwas, das im Kern gerade erst dazukam.
   */
  async clearList(all: boolean) {
    const ids = this.listed.filter((i) => all || i.state === "done").map((i) => i.id);
    if (!ids.length || this.#isBusy()) return;
    this.bulk = "clear";
    await this.removeItems(ids, "keep");
    this.bulk = null;
  }

  async pauseAll() {
    const ids = this.listed.filter(pausable).map((i) => i.id);
    await (this.scoped ? this.#bulkItems("pause", "pause_items", ids) : this.#bulk("pause", "pause_all", ids));
  }

  async resumeAll() {
    const ids = this.listed.filter(resumable).map((i) => i.id);
    await (this.scoped ? this.#bulkItems("resume", "resume_items", ids) : this.#bulk("resume", "resume_all", ids));
  }

  async #bulk(kind: "pause" | "resume", cmd: string, affected: number[], args: Record<string, unknown> = {}) {
    if (this.#isBusy()) return;
    const ids = affected.filter((id) => !this.pending[id]);
    this.bulk = kind;
    for (const id of ids) {
      this.pending[id] = kind === "pause" ? "pause" : "start";
      delete this.starting[id];
    }
    await this.#patient(tr(kind === "pause" ? "Pausieren dauert noch …" : "Fortsetzen dauert noch …"), this.#call(cmd, args));
    for (const id of ids) delete this.pending[id];
    this.bulk = null;
  }

  #drop(ids: number[]) {
    const gone = new Set(ids);
    for (const id of ids) {
      this.#removing.add(id);
      this.#byId.delete(id);
      delete this.live[id];
      delete this.starting[id];
    }
    this.items = this.items.filter((i) => !gone.has(i.id));
    this.#checkMenu();
    this.trimSelection();
    this.archiveOffers = this.archiveOffers.filter((o) => !gone.has(o.id));
  }

  /** `back`: nicht entfernt, taucht mit der nächsten Liste wieder auf */
  async #finishRemoval(ids: number[], back: number[]) {
    const release = (list: number[]) => list.forEach((id) => this.#removing.delete(id));
    release(back);
    // Den Rest erst nach einer frischen Liste freigeben: eine ältere enthält ihn noch
    await this.refresh();
    release(ids);
  }

  /** Verschwindet ein Eintrag, schließt sein Menü. */
  #checkMenu() {
    if (this.menu && !this.menu.ids.every((id) => this.#byId.has(id))) this.menu = null;
  }

  get #selection(): Selection {
    return { current: this.#current, anchor: this.#anchor, marked: this.marked };
  }

  #select(next: Selection, reveal: Reveal | null = null) {
    for (const id of [...this.marked]) if (!next.marked.has(id)) this.marked.delete(id);
    for (const id of next.marked) this.marked.add(id);
    this.#current = next.current;
    this.#anchor = next.anchor;
    if (reveal) this.reveal = reveal;
  }

  /** Klick auf eine Zeile, mit Strg dazu oder weg, mit Umschalt ein Bereich */
  click(id: number, mods: Mods = {}) {
    const next = byClick(this.#selection, id, this.#rowIds, mods, this.#parts);
    // Abgewählt: bliebe der Fokus hier, wirkte Enter auf genau diesen Eintrag
    const still = markState(next.marked, this.#parts(id)) === "none";
    this.#select(next, !still ? { id } : next.current !== null ? { id: next.current, still } : null);
  }

  /** Pfeile, Umschalt+Pfeil, Strg+A und Esc. Liefert, ob die Taste zur Auswahl gehört. */
  selectByKey(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "shiftKey" | "altKey">): boolean {
    const next = byKey(this.#selection, this.#rowIds, e, this.#parts);
    if (next) this.#select(next, e.key.startsWith("Arrow") && next.current !== null ? { id: next.current } : null);
    return !!next;
  }

  /** Was nicht mehr zu sehen ist, fällt aus der Auswahl (Filter, Suche, neue Liste). */
  trimSelection() {
    const now = this.#rowIds;
    const next = trim(this.#selection, this.#shown, now, this.#parts);
    this.#shown = now;
    if (next.marked !== this.marked) this.#select(next);
  }

  /** Zeile im Fokus, auf die eine Taste statt auf die Auswahl wirkt (siehe `rowToPick`) */
  rowForKey(focus: { id: number; self: boolean } | null, framed: number | null): number | null {
    return rowToPick(focus, framed, { has: (id) => this.markState(id) === "all", size: this.marked.size });
  }

  selectAll() {
    this.#select(markOnly(this.#selection, this.#rowIds, this.#parts));
  }

  /**
   * Kontextmenü an dieser Stelle. Die Zeile `id` wird ausgewählt, außer sie gehört schon zur
   * Auswahl. Ohne `id` ist es das Menü der leeren Fläche.
   */
  openMenu(at: { x: number; y: number }, id: number | null) {
    // Ohne `reveal`: Rollen schließt das Menü
    if (id !== null && this.markState(id) !== "all") this.#select(pick(id, this.#parts));
    const items = id === null ? [] : this.markedItems;
    const ids = items.map((i) => i.id);
    const order = this.visible.map((i) => i.id);
    const one = items.length === 1 ? items[0] : null;
    const queue = queueOrder(this.items);
    const pack = id === null ? null : this.markedPack;
    const archive = pack && archiveToOffer(pack.parts[0], this.items);
    const entries = !items.length
      ? emptyMenu(order.length)
      : menuFor(items, {
          moves: possibleMoves(queue, order, ids, this.#packParts(), this.#loadingParts()),
          archive: one && archivePick(archiveParts(one, this.visible).length, archiveParts(one, this.items).length),
          busy: one ? !!this.pending[one.id] : this.bulk !== null,
          starting: !!one && !!this.starting[one.id],
          moving: ids.some((id) => this.files.isMoving(id)),
          missing: items.every((i) => this.files.isMissing(i)),
          pack: pack && { open: this.#open.has(pack.key), ready: !!archive && !this.files.isMissing(archive) },
        });
    this.menu = { ...at, ids, entries, order };
  }

  /** Sichtbare Teile je Paket */
  #packParts = (): number[][] => [...this.#packs.keys()].map((row) => [...this.#parts(row)]);

  #loadingParts = () => loadingParts([...this.#packs.values()].map((p) => p.parts));

  /** Einträge in der Warteschlange verschieben, mehrere als Block. Laufendes bleibt, wo es ist. */
  async move(ids: number[], to: Move) {
    const order = queueOrder(this.items);
    const plan = planRows(order, this.visible.map((i) => i.id), ids, to, this.#packParts(), this.#loadingParts());
    if (!plan) return;
    this.#toQueue();
    if (this.#current !== null && this.#parts(this.#current).some((id) => plan.ids.includes(id))) this.reveal = { id: this.#current };
    await this.#reorder(order, plan);
  }

  /**
   * Zeile `id` mit der Maus angefasst. Ist sie markiert, kommen alle markierten mit. Bei einem
   * Paket reicht ein Teil, der noch wartet. Liefert, ob sie sich ziehen lässt. Ein Hinweis sagt, warum es gerade nicht geht.
   */
  startDrag(id: number): boolean {
    const movable = new Set(queueOrder(this.items));
    if (!this.#parts(id).some((i) => movable.has(i))) return false;
    const hidden = searchWords(this.query).length > 0 || (this.filter !== "all" && this.filter !== "queued");
    if (hidden) {
      this.#announce("drag", null, () => ({ kind: "info", text: tr("Zum Verschieben Suche und Filter aufheben") }));
      return false;
    }
    this.#toQueue();
    // Ohne `reveal`: Die Liste soll unter der Maus nicht rollen
    if (this.markState(id) !== "all") this.#select(pick(id, this.#parts));
    this.drag = { ids: new Set(this.markedItems.map((i) => i.id).filter((i) => movable.has(i))), order: this.visible.map((i) => i.id) };
    return true;
  }

  /** Loslassen vor Zeile `slot`, nie mitten in einem fremden Paket. Ohne Angabe bleibt alles, wie es war. */
  async endDrag(slot: number | null = null) {
    const drag = this.drag;
    if (!drag) return;
    const order = queueOrder(this.items);
    const plan = slot === null ? null : planRowDrop(this.rows, order, [...drag.ids], slot);
    this.drag = null;
    if (plan) await this.#reorder(order, plan);
  }

  /** Verschieben zeigt die Warteschlange, sonst sähe man nicht, was sich ändert. */
  #toQueue() {
    if (this.sort.key === "queue") return;
    this.sortBy("queue");
    this.#announce("order", null, () => ({ kind: "info", text: tr("Nach „Warteschlange“ sortiert, damit du die neue Reihenfolge siehst.") }));
  }

  async #reorder(order: number[], plan: Plan) {
    applyMove(order, plan.ids, plan.before).forEach((id, i) => (this.#byId.get(id)!.position = i + 1));
    this.#moveRev++;
    // Derselbe Block nochmal, bevor der letzte Schritt abging: nur das letzte Ziel zählt
    const last = this.#moves.at(-1);
    if (last && last.ids.join() === plan.ids.join()) last.before = plan.before;
    else this.#moves.push(plan);
    if (this.#moving) return;
    this.#moving = true;
    for (let next = this.#moves.shift(); next; next = this.#moves.shift()) await this.#call("reorder", { ...next }, false);
    this.#moving = false;
    this.#moveRev++;
    await this.refresh();
  }

  /** Alle sichtbaren Teile desselben Archivs markieren */
  selectArchive(item: Item) {
    this.#select(markOnly(this.#selection, archiveParts(item, this.visible).map((i) => i.id)));
    // Stecken sie in einem zugeklappten Paket, ist das die aktuelle Zeile
    this.trimSelection();
  }

  /** Alle markierten entfernen, der nächste rückt nach. Mit `files` auch die Dateien. */
  removeSelected(files = false) {
    this.requestRemoval(this.markedItems.map((i) => i.id), { files, follow: true });
  }

  async pauseMarked() {
    await this.pauseItems(this.markedItems.map((i) => i.id));
  }

  async resumeMarked() {
    await this.resumeItems(this.markedItems.map((i) => i.id));
  }

  /** Unpassende Einträge werden übersprungen. */
  async pauseItems(ids: number[]) {
    const todo = this.#only(ids, pausable);
    if (ids.length > 1) await this.#bulkItems("pause", "pause_items", todo);
    else if (todo.length) await this.pause(todo[0]);
  }

  /** Mehrere werden nur eingereiht und verdrängen niemanden, ein einzelner startet sofort. */
  async resumeItems(ids: number[]) {
    const todo = this.#only(ids, resumable);
    if (ids.length > 1) await this.#bulkItems("resume", "resume_items", todo);
    else if (todo.length) await this.resume(todo[0]);
  }

  #only(ids: number[], affects: (i: Item) => boolean): number[] {
    return ids.filter((id) => {
      const it = this.#byId.get(id);
      return !!it && affects(it);
    });
  }

  async #bulkItems(kind: "pause" | "resume", cmd: string, ids: number[]) {
    if (ids.length) await this.#bulk(kind, cmd, ids, { ids });
  }

  /** Läuft oder wartet etwas davon: pausieren, sonst fortsetzen. Ein einzelner startet sofort. */
  async togglePause() {
    await (tally(this.markedItems).pausable ? this.pauseMarked() : this.resumeMarked());
  }

  /** Enter und Doppelklick: Fertiges öffnen, Angehaltenes fortsetzen. Mehrere und Pakete öffnet es nie. */
  async activate() {
    const [it] = this.markedItems;
    if (this.selected !== null && this.selected < 0) await this.resumeMarked();
    else if (!this.multi && it && this.files.isMissing(it)) this.requestReload([it.id]);
    else if (!this.multi && it?.state === "done") await this.openFile(it.id);
    else await this.resumeMarked();
  }

  /** Adressen untereinander, in der sichtbaren Reihenfolge. Der Filter spielt keine Rolle mehr. */
  async copyLinks(ids: number[]) {
    const wanted = new Set(ids);
    const urls = arrange(this.items.filter((i) => wanted.has(i.id)), this.sort, this.packIndex).map((i) => i.url);
    if (urls.length) await this.copy(urls.join("\n"), trn(urls.length, "Link kopiert", "{n} Links kopiert"));
  }

  async copy(text: string, done: string) {
    if (await copyText(text)) this.toast("success", done);
    else this.toast("error", tr("Kopieren hat nicht geklappt"));
  }

  /** Ohne `dir` den Download-Ordner */
  async openFolder(dir: string | null = null) {
    await this.#call("open_folder", { dir }, false);
  }

  async openFile(id: number) {
    await this.#call("open_file", { id }, false);
  }
  async showInFolder(id: number) {
    await this.#call("show_in_folder", { id }, false);
  }
  async setLimit(bps: number) {
    await this.saveSettings({ limit_bps: bps });
  }

  /** Meldet Fehler als Hinweis. Liefert, ob der Befehl geklappt hat. */
  async #call(cmd: string, args: Record<string, unknown>, reload = true): Promise<boolean> {
    let ok = true;
    try {
      await invoke(cmd, args);
    } catch (e) {
      ok = false;
      this.toast("error", report(e));
    }
    if (reload) await this.refresh();
    return ok;
  }
}

export const FILTERS: Filter[] = [
  "all", "active", "queued", "done", "failed",
  "video", "audio", "archive", "program", "document", "image", "other",
];

const pausable = (i: Item) => i.state === "running" || i.state === "queued";
const resumable = (i: Item) => i.state === "paused" || i.state === "failed";

function matches(it: Item, f: Filter): boolean {
  switch (f) {
    case "all": return true;
    case "active": return it.state === "running";
    case "queued": return it.state === "queued" || it.state === "paused";
    case "done": return it.state === "done";
    case "failed": return it.state === "failed";
    default: return kindOf(it.filename) === f;
  }
}

const storedSort = () => parseSort(stored(SORT_KEY));
const storedPacks = () => parsePacks(stored(PACKS_KEY));

function stored(key: string): string | null {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function remember(key: string, value: unknown) {
  try {
    localStorage.setItem(key, JSON.stringify(value));
  } catch {
    // Gilt dann nur bis zum Beenden
  }
}

/** Scheitert mit `message`, wenn die Antwort nach `ms` noch fehlt. */
async function within<T>(ms: number, answer: Promise<T>, message: string): Promise<T> {
  let timer: ReturnType<typeof setTimeout> | undefined;
  const late = new Promise<never>((_, fail) => (timer = setTimeout(() => fail(message), ms)));
  try {
    return await Promise.race([answer, late]);
  } finally {
    clearTimeout(timer);
  }
}

function shorten(url: string): string {
  return url.length > 60 ? url.slice(0, 57) + "…" : url;
}

export const dl = new Downloads();
