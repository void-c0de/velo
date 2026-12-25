// Teil antippen: Der Nutzer zeigt auf ein Teil der Oberfläche, `block` ist danach der Baustein dazu.
// Was dabei bedienbar bleiben soll (die Leiste), trägt das Attribut `data-pick-ignore`.

import type { Block } from "./blocks";

class Pick {
  /** Läuft der Modus? Dann löst kein Klick und keine Taste etwas anderes aus. */
  active = $state(false);
  /** Zuletzt angetippter Baustein */
  block = $state<Block | null>(null);
  /** Zählt jedes Antippen, auch zweimal dasselbe Teil */
  count = $state(0);

  start() {
    this.block = null;
    this.active = true;
  }

  stop() {
    this.active = false;
  }

  take(block: Block) {
    this.block = block;
    this.count++;
  }
}

export const pick = new Pick();
