import { invoke } from "@tauri-apps/api/core";

interface UpdateStatus {
  current: string;
  available: string | null;
}

const HOUR = 60 * 60 * 1000;

export class Updates {
  status = $state<UpdateStatus | null>(null);
  error = $state("");
  phase = $state<"idle" | "checking" | "installing">("idle");
  #started = false;
  #failed = false;

  /** Sucht von selbst: gleich und alle sechs Stunden, nach einem Fehlschlag (kein VPN, kein Netz) früher. */
  start(announce: (version: string) => void) {
    if (this.#started) return;
    this.#started = true;
    const run = async () => {
      const version = await this.check(true);
      if (version) announce(version);
      setTimeout(run, this.#failed ? HOUR / 4 : 6 * HOUR);
    };
    void run();
  }

  /** @param quiet  Automatischer Lauf: Ein Fehlschlag ändert nichts und bleibt still */
  async check(quiet = false): Promise<string | null> {
    if (this.phase !== "idle") return null;
    const previous = this.status?.available;
    this.phase = "checking";
    if (!quiet) this.error = "";
    try {
      this.status = await invoke<UpdateStatus>("check_for_update");
      this.error = "";
      this.#failed = false;
      return this.status.available !== previous ? this.status.available : null;
    } catch (e) {
      this.#failed = true;
      if (!quiet) {
        this.status = null;
        this.error = String(e);
      }
      return null;
    } finally {
      this.phase = "idle";
    }
  }

  async install() {
    const version = this.status?.available;
    if (!version || this.phase !== "idle") return;
    this.phase = "installing";
    this.error = "";
    try {
      await invoke("install_update", { version });
    } catch (e) {
      this.error = String(e);
      this.phase = "idle";
    }
  }
}

export const updates = new Updates();
