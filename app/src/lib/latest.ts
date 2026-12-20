/**
 * Schreibt immer nur einen Stand auf einmal. Kommen inzwischen neue, zählt nur der letzte.
 * So kann ein alter Wert nie einen neueren überholen.
 */
export class LatestWriter<T> {
  #next: { value: T } | null = null;
  #run: Promise<void> | null = null;
  #write: (value: T) => Promise<void>;

  constructor(write: (value: T) => Promise<void>) {
    this.#write = write;
  }

  /** Fertig, sobald dieser oder ein neuerer Stand geschrieben ist. */
  push(value: T): Promise<void> {
    this.#next = { value };
    return (this.#run ??= this.#drain());
  }

  async #drain() {
    try {
      while (this.#next) {
        const { value } = this.#next;
        this.#next = null;
        try {
          await this.#write(value);
        } catch (e) {
          // Überholt: nur der Fehler des letzten Standes zählt
          if (!this.#next) throw e;
        }
      }
    } finally {
      this.#run = null;
    }
  }
}
