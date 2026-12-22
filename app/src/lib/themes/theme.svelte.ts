// Aktuelles Theme: setzt die Kennung am Dokument, danach richten sich themes.css und die Leinwand.

import { LOOKS, type Look, type ThemeId } from "./looks";

class Theme {
  id = $state<ThemeId>("standard");
  light = $state(false);

  /** null beim Standard: Dann scheint wie bisher das Fensterglas von Windows durch */
  look: Look | null = $derived(this.id === "standard" ? null : this.id === "liquid" && this.light ? LOOKS["liquid-light"] : LOOKS[this.id]);

  set(id: ThemeId, light = false) {
    this.id = id;
    this.light = light;
    const root = document.documentElement;
    if (id === "standard") delete root.dataset.theme;
    else root.dataset.theme = id;
    root.dataset.tone = this.look?.light ? "light" : "dark";
  }
}

export const theme = new Theme();
