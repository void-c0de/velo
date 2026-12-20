import { describe, expect, it } from "vitest";
import { decodeText, dragKind, readTextFiles } from "./drop";

const bytes = (...b: number[]) => new Uint8Array(b);
const file = (name: string, text = "https://a.test/x.zip", type = "") => ({
  name, type, size: text.length, arrayBuffer: async () => new TextEncoder().encode(text).buffer as ArrayBuffer,
});

describe("dragKind", () => {
  it("Links gehen vor, auch wenn der Browser ein Bild als Datei mitgibt", () => {
    expect(dragKind(["text/plain"])).toBe("links");
    expect(dragKind(["text/x-moz-url", "text/uri-list", "Files"])).toBe("links");
    expect(dragKind(["Files"])).toBe("files");
    expect(dragKind(["application/x-foo"])).toBeNull();
    expect(dragKind([])).toBeNull();
  });
});

describe("decodeText", () => {
  it("liest UTF-8 und das „Unicode“ des Windows-Editors", () => {
    expect(decodeText(new TextEncoder().encode("Grüße"))).toBe("Grüße");
    expect(decodeText(bytes(0xef, 0xbb, 0xbf, 0x41))).toBe("A");
    expect(decodeText(bytes(0xff, 0xfe, 0x41, 0, 0x42, 0))).toBe("AB");
    expect(decodeText(bytes(0xfe, 0xff, 0, 0x41))).toBe("A");
  });
});

describe("readTextFiles", () => {
  it("liest nur Textdateien", async () => {
    expect(await readTextFiles([file("a.TXT", "eins"), file("film.mkv", "x"), file("liste", "zwei", "text/plain")])).toBe("eins\nzwei");
  });
  it("ohne Textdatei kommt null", async () => {
    expect(await readTextFiles([file("film.mkv")])).toBeNull();
    expect(await readTextFiles([])).toBeNull();
  });
  it("zu große Dateien werden abgelehnt", async () => {
    await expect(readTextFiles([{ ...file("a.txt"), size: 50 * 1024 * 1024 }])).rejects.toThrow("a.txt ist zu groß");
  });
});
