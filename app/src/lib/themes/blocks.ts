// Der Baukasten: Ein Theme ist nur eine Vorauswahl, jeder Baustein lässt sich einzeln tauschen.
// Einen neuen Wert trägt man hier ein und legt die passende Datei dazu an, sonst nirgends.

/** Machart eines Bedienelements. Jedes Teil wählt seine eigene, unabhängig von allen anderen. */
const STYLES = ["velo", "glass", "breeze", "gloss", "flat", "outline"] as const;

export const BLOCKS = {
  // Farben
  /** nur Farben, sonst nichts */
  palette: ["velo", "liquid", "plasma", "aurora", "aero", "prisma", "rain", "ink", "paper", "terminal"],
  tone: ["dark", "light"],
  // Hintergrund
  /** Was hinter der Oberfläche liegt. „window“ ist das Fensterglas von Windows (Mica oder Acrylic). */
  scene: ["window", "wallpaper", "aurora", "prisma", "rain", "plain"],
  /** Woraus die großen Flächen sind. „solid“ ist deckend, ganz ohne Glas. */
  glass: ["none", "soft", "liquid", "gloss", "solid"],
  // Fenster
  /** Anordnung: randlos, schwebende Karten oder ein Blatt im Rahmen */
  layout: ["classic", "floating", "framed"],
  /** Fensterknöpfe samt ihrer Seite */
  controls: ["windows", "mac", "kde", "aero"],
  corners: ["square", "small", "round", "pill"],
  density: ["compact", "normal", "airy"],
  // Knöpfe und Felder
  /** Hauptknopf („Laden“) */
  primary: STYLES,
  /** Knöpfe mit Text */
  button: STYLES,
  /** Knöpfe nur mit Symbol */
  tool: STYLES,
  /** Link- und Suchfeld, Eingaben */
  field: STYLES,
  /** Schalter, Regler, Häkchen */
  toggle: STYLES,
  /** Menüs, Dialoge, Hinweise */
  popup: STYLES,
  // Liste
  row: STYLES,
  /** Fortschrittsbalken */
  bar: [...STYLES, "blocks"],
  /** Symbol der Dateiart */
  fileicon: STYLES,
  /** Markierung in der Seitenleiste */
  nav: STYLES,
  /** Tempo-Kurve */
  graph: ["area", "line", "bars"],
  // Schrift und Symbole
  font: ["system", "inter", "noto", "mono"],
  icons: ["line", "thin", "bold", "duo"],
} as const;

/** Reihenfolge und Gruppen in der Auswahl. Die Überschriften sind deutsche Schlüssel für tr(). */
export const GROUPS: { title: string; blocks: (keyof typeof BLOCKS)[] }[] = [
  { title: "Farben", blocks: ["palette", "tone"] },
  { title: "Hintergrund", blocks: ["scene", "glass"] },
  { title: "Fenster", blocks: ["layout", "controls", "corners", "density"] },
  { title: "Knöpfe und Felder", blocks: ["primary", "button", "tool", "field", "toggle", "popup"] },
  { title: "Liste", blocks: ["row", "bar", "fileicon", "nav", "graph"] },
  { title: "Schrift und Symbole", blocks: ["font", "icons"] },
];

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

/** Selbst getauschte Bausteine. Dazu kommt `accent`, eine freie Farbe als „#rrggbb“. */
export type Own = Partial<Record<string, string>>;

/** Eigenes Theme: ein Preset samt den eigenen Bausteinen, unter einem Namen gespeichert */
export interface SavedLook {
  name: string;
  theme: string;
  own: Own;
}

/** Einstellung des Nutzers: das Theme und nur die Bausteine, die er selbst getauscht hat */
export interface LookSettings {
  theme: string;
  own: Own;
  saved: SavedLook[];
  /** Bewegte Hintergründe: voll, ruhig (30 Bilder/s, langsamer) oder Standbild */
  motion: "full" | "calm" | "still";
  /** Fenster-Effekte gehören zu keinem Theme und sind ab Werk aus */
  wobble: boolean;
  genie: boolean;
  burn: boolean;
}

export const DEFAULT_LOOK: LookSettings = { theme: "standard", own: {}, saved: [], motion: "full", wobble: false, genie: false, burn: false };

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
