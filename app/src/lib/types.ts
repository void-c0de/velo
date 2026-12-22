// Spiegelt die Rust-Typen aus velo-core / velo-store.

import { type LangSetting } from "./i18n.svelte";
import type { LookSettings } from "./themes/blocks";

export type DlState = "queued" | "running" | "paused" | "done" | "failed";

export interface Item {
  id: number;
  url: string;
  filename: string;
  path: string;
  size: number | null;
  done: number;
  state: DlState;
  error: string | null;
  resumable: boolean;
  category: string | null;
  created_at: number;
  retry_at?: number | null;
  scheduled_at?: number | null;
  pause_at?: number | null;
  /** Platz in der Warteschlange, kleinere starten zuerst */
  position?: number | null;
  /** fertig seit (Unix-Sekunden) */
  finished_at?: number | null;
}

/** Antwort von `add_url`: neu, angefangener fortgesetzt, schon da */
/** Liegt schon fertig auf der Platte */
export interface Duplicate {
  id: number;
  filename: string;
  path: string;
}

export type Added = "new" | "resumed" | "already";

/** Was `remove_items` mit fertigen Dateien macht. Reste von Unfertigem löscht es immer. */
export type FileMode = "keep" | "trash" | "delete";

/** Antwort von `remove_items`: Gescheiterte bleiben in der Liste */
export interface Removed {
  removed: number[];
  failed: { id: number; reason: string }[];
}

/** Laufender (`active`) oder wartender Umzug. Ohne `total` wird nicht kopiert. */
export interface MoveView {
  id: number;
  done: number;
  total: number;
  active: boolean;
}

/** Antwort von `move_items` je Eintrag */
export interface Moved {
  id: number;
  path: string;
  error: string | null;
}

/** Knopf in einem Hinweis */
export interface ToastAction {
  label: string;
  run: () => void;
}

/** Antwort von `disk_space`. `free`: null, wenn unbekannt */
export interface DiskSpace {
  dir: string;
  drive: string;
  free: number | null;
}

/** Was mit einer Datei passiert, die schon am Ziel liegt */
export type Existing = "skip" | "rename" | "replace";

/** Befehl, der für einen Eintrag gerade läuft */
export type Pending = "pause" | "start";

export interface SegView {
  start: number;
  committed: number;
  end: number;
  active: boolean;
}

export interface Tick {
  id: number;
  state: DlState;
  done: number;
  total: number | null;
  speed: number;
  connections: number;
  segments: SegView[] | null;
  error: string | null;
}

export type Kind = "video" | "audio" | "archive" | "program" | "document" | "image" | "other";

export type Filter = "all" | "active" | "queued" | "done" | "failed" | Kind;

export type WindowEffect = "mica" | "mica-alt" | "acrylic";

export interface Settings {
  download_dir: string;
  max_parallel: number;
  connections: number;
  /** Netzwerkschnittstelle (z. B. VPN-Adapter), null = alle */
  interface: string | null;
  window_effect: WindowEffect;
  /** Mit Windows starten (minimiert im Tray) */
  autostart: boolean;
  /** Mehr als `max_parallel` Downloads starten, solange das Gesamttempo steigt */
  auto_parallel: boolean;
  /** PC nicht schlafen lassen, solange geladen oder entpackt wird */
  keep_awake: boolean;
  /** Windows-Benachrichtigung, wenn alles fertig ist oder etwas fehlschlägt */
  notify: boolean;
  /** Fertige Archive entpacken: fragen, von selbst oder nie */
  unpack: "ask" | "auto" | "never";
  /** Was nach fehlerfreiem Entpacken mit den Archivteilen geschieht */
  after_unpack: FileMode;
  /** Sprache der Oberfläche, „auto“ folgt Windows */
  language?: LangSetting;
  /** Tempolimit für alles zusammen in Bytes/s, 0 = unbegrenzt */
  limit_bps: number;
  /** Aussehen und Fenster-Effekte */
  look?: LookSettings;
}

export interface NetStatus {
  interface: string | null;
  ip: string | null;
  blocked: boolean;
}

export interface NetInterface {
  name: string;
  ips: string[];
}

export type LinkKind = "direct" | "video" | "torrent" | "magnet" | "hoster" | "page";

export interface GrabLink {
  url: string;
  kind: LinkKind;
  host: string;
  name: string | null;
}

export interface GrabPackage {
  name: string;
  members: number[];
}

export interface LinkCheck {
  url: string;
  kind: LinkKind;
  status: "online" | "offline" | "limited" | "captcha" | "browser" | "unsupported";
  size: number | null;
  filename: string | null;
  content_type: string | null;
  resumable: boolean;
  message: string | null;
  retry_at?: number | null;
  /** Dateien eines Hoster-Ordners/einer Liste */
  children?: HosterFile[];
  /** Funde auf einer Webseite: nicht vorauswählen */
  optional?: boolean;
}

/** Link, den Velo über den Browser holt */
export interface BrowserJob {
  id: string;
  name: string;
  host: string;
  /** „paused“: aus der letzten Sitzung, wartet auf „Fortsetzen“ */
  status: "waiting" | "open" | "working" | "captcha" | "manual" | "paused";
  /** Wartet, bis ein Download-Platz frei wird */
  no_slot: boolean;
  /** Der Platz ist für eine Seite vergeben, die noch offen ist */
  page_first: boolean;
}

/** Archiv, das Velo entpackt oder zum Entpacken anbietet */
export interface ArchiveJob {
  /** Nummer des Auftrags. Die des Eintrags kann nach dem Aufräumen neu vergeben sein. */
  key: number;
  /** Eintrag von Teil 1 */
  id: number;
  name: string;
  status: "offered" | "waiting" | "running" | "cleaning" | "password" | "problem" | "done";
  percent: number;
  /** Bei „password“ und „problem“. Ohne Text stimmt etwas mit den Teilen nicht. */
  error: string | null;
  /** Dort liegt das Entpackte */
  folder: string | null;
  note: string | null;
}

/** Teil eines Archivs, der dem Entpacken im Weg steht */
export interface PartProblem {
  /** Eintrag in der Liste. Ohne ihn kann Velo den Teil nicht neu laden. */
  id: number | null;
  name: string;
  kind: "missing" | "loading" | "stopped" | "size" | "same" | "other" | "damaged" | "suspect";
  /** „same“: Name des gleichen Teils, „other“: Nummer laut Inhalt */
  detail: string | null;
}

/** Antwort von `test_archive` */
export interface ArchiveTest {
  parts: number;
  files: number;
  damaged: string[];
  /** Vielleicht stimmt auch nur das Passwort nicht */
  doubt: boolean;
  problems: PartProblem[];
  /** Was `check_archive_parts` zu Beginn der Prüfung gesagt hätte */
  look: PartProblem[];
}

export interface HosterFile {
  url: string;
  filename: string | null;
  size: number | null;
  headers: [string, string][];
  package: string | null;
}
