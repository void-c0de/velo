// Was ins Fenster gezogen wird: Links, Text oder Textdateien mit Links.

const MAX_TEXT_FILE = 10 * 1024 * 1024;

type DroppedFile = Pick<File, "name" | "type" | "size" | "arrayBuffer">;

/** Links gehen vor: Ein Bild aus dem Browser bringt Adresse und Datei mit. */
export function dragKind(types: readonly string[]): "links" | "files" | null {
  if (["text/uri-list", "text/plain", "text/html"].some((t) => types.includes(t))) return "links";
  return types.includes("Files") ? "files" : null;
}

/** UTF-8, oder UTF-16 mit Kennung am Anfang (Windows-Editor: „Unicode“) */
export function decodeText(data: Uint8Array): string {
  const bom = data[0] === 0xff && data[1] === 0xfe ? "utf-16le" : data[0] === 0xfe && data[1] === 0xff ? "utf-16be" : "utf-8";
  return new TextDecoder(bom).decode(data);
}

/** Inhalt aller Textdateien, null wenn keine dabei ist. */
export async function readTextFiles(files: DroppedFile[]): Promise<string | null> {
  const texts = files.filter((f) => /\.txt$/i.test(f.name) || f.type === "text/plain");
  if (!texts.length) return null;
  const big = texts.find((f) => f.size > MAX_TEXT_FILE);
  if (big) throw new Error(`${big.name} ist zu groß`);
  return (await Promise.all(texts.map(async (f) => decodeText(new Uint8Array(await f.arrayBuffer()))))).join("\n");
}
