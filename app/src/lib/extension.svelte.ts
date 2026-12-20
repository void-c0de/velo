// Browser-Erweiterung: Stand in den Einstellungen und der einmalige Hinweis für neue Nutzer.

import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export interface BrowserView {
  id: string;
  name: string;
  /** Letzte Meldung der Erweiterung, null: noch nie */
  seen: { at: number; version: string | null } | null;
  outdated: boolean;
}

export interface ExtensionStatus {
  browsers: BrowserView[];
  /** Hat sich die Erweiterung aus irgendeinem Browser schon gemeldet? */
  connected: boolean;
  /** Dateien, die der Installer mitbringt. Im Entwicklungsbuild fehlen sie. */
  firefox_file: boolean;
  folder: string | null;
}

const HINT_KEY = "velo.extension-hint";

function wasDismissed(): boolean {
  try {
    return localStorage.getItem(HINT_KEY) !== null;
  } catch {
    return false;
  }
}

class Extension {
  status = $state.raw<ExtensionStatus | null>(null);
  #dismissed = $state(wasDismissed());

  /** Mitgeliefert und für einen der installierten Browser zu gebrauchen */
  available = $derived(!!this.status?.browsers.some((b) => this.installable(b)));
  /** Nur solange es noch nie eine Verbindung gab und der Nutzer ihn nicht weggeklickt hat */
  hint = $derived(this.available && !this.status?.connected && !this.#dismissed);

  async start() {
    await listen("velo://extension", () => void this.refresh());
    await this.refresh();
  }

  async refresh() {
    this.status = (await invoke<ExtensionStatus>("extension_status").catch(() => null)) ?? this.status;
  }

  installable(b: BrowserView): boolean {
    return b.id === "firefox" ? !!this.status?.firefox_file : !!this.status?.folder;
  }

  dismiss() {
    this.#dismissed = true;
    try {
      localStorage.setItem(HINT_KEY, "1");
    } catch {
      // Gilt dann nur bis zum Beenden
    }
  }
}

export const extension = new Extension();
