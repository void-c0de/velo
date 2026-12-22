// Der Baukasten: Ein Theme ist nur eine Vorauswahl, jeder Baustein lässt sich einzeln tauschen.
// Einen neuen Wert trägt man hier ein und legt die passende Datei dazu an, sonst nirgends.

export const BLOCKS = {
  /** Farben, mehr nicht */
  palette: ["velo", "liquid", "plasma", "aurora", "aero", "prisma", "rain"],
  tone: ["dark", "light"],
  /** Was hinter der Oberfläche liegt. „window“ ist das Fensterglas von Windows (Mica oder Acrylic). */
  scene: ["window", "wallpaper", "aurora", "prisma", "rain", "plain"],
  /** Woraus die Flächen sind */
  glass: ["none", "soft", "liquid", "gloss"],
  /** Anordnung: randlos, schwebende Karten oder ein Blatt im Rahmen */
  layout: ["classic", "floating", "framed"],
  /** Fensterknöpfe samt ihrer Seite */
  buttons: ["windows", "mac", "kde", "aero"],
  /** Form der Bedienelemente: Knöpfe, Balken, Zeilen, Symbole */
  shape: ["velo", "soft", "breeze", "gloss"],
  font: ["system", "inter", "noto"],
} as const;

export type Block = keyof typeof BLOCKS;
export type Blocks = { [B in Block]: (typeof BLOCKS)[B][number] };

/** Fertige Mischung. Liegt je in einer eigenen Datei unter presets/ und meldet sich von selbst an. */
export interface Preset {
  id: string;
  /** Eigenname, wird nicht übersetzt */
  name: string;
  /** Ein Satz für die Auswahl, deutscher Schlüssel für tr() */
  text: string;
  order: number;
  blocks: Blocks;
}

/** Einstellung des Nutzers: das Theme und nur die Bausteine, die er selbst getauscht hat */
export interface LookSettings {
  theme: string;
  own: Partial<Record<string, string>>;
  /** Bewegte Hintergründe: voll, ruhig (30 Bilder/s, langsamer) oder Standbild */
  motion: "full" | "calm" | "still";
  /** Fenster-Effekte gehören zu keinem Theme und sind ab Werk aus */
  wobble: boolean;
  genie: boolean;
  burn: boolean;
}

export const DEFAULT_LOOK: LookSettings = { theme: "standard", own: {}, motion: "full", wobble: false, genie: false, burn: false };

/** Was das Fenster selbst wissen muss (Befehl `apply_look`) */
export interface WindowLook {
  /** „none“: Die Oberfläche malt ihren Hintergrund selbst */
  material: "mica" | "mica-alt" | "acrylic" | "none";
  /** Eckenradius in CSS-Pixeln */
  radius: number;
  light: boolean;
}

/** Lage von Fenster und Bildschirm in echten Pixeln, dazu das Hintergrundbild (Befehl `backdrop`, Ereignis `velo://backdrop`) */
export interface Backdrop {
  window: { x: number; y: number };
  monitor: { x: number; y: number; w: number; h: number };
  /** Ändert sich mit dem Bild. null: kein Bild, nur `color` */
  image: string | null;
  fit: "fill" | "fit" | "stretch" | "tile" | "center" | "span";
  /** Alle Bildschirme zusammen, für „span“ */
  desktop: { x: number; y: number; w: number; h: number };
  color: string;
}
