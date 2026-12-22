import { describe, expect, it } from "vitest";
import { bytes, eta, extractUrls, kindOf, limitText, parseLimit, percent, speed } from "./format";

describe("bytes", () => {
  it("formatiert mit deutschem Komma", () => {
    expect(bytes(0)).toBe("0 B");
    expect(bytes(1023)).toBe("1023 B");
    expect(bytes(1536)).toBe("1,50 KB");
    expect(bytes(15 * 1024 * 1024)).toBe("15,0 MB");
    expect(bytes(250 * 1024 ** 3)).toBe("250 GB");
    expect(bytes(null)).toBe("–");
  });
  it("speed", () => {
    expect(speed(0)).toBe("–");
    expect(speed(2 * 1024 * 1024)).toBe("2,00 MB/s");
  });
});

describe("Tempolimit", () => {
  const MB = 1024 * 1024;
  it("liest freie Werte in MB/s mit Komma oder Punkt", () => {
    expect(parseLimit("3,5")).toBe(3.5 * MB);
    expect(parseLimit(" 3.5 MB/s ")).toBe(3.5 * MB);
    expect(parseLimit("120")).toBe(120 * MB);
    expect(parseLimit("0")).toBe(0);
  });
  it("sehr kleine Werte bremsen, heben das Limit aber nicht auf", () => {
    expect(parseLimit("0,0001")).toBe(1024);
  });
  it("Unsinn gilt nicht", () => {
    for (const text of ["", "abc", "-3", "1,2,3", "1e3", "9999999", "Infinity"]) expect(parseLimit(text), text).toBeNull();
  });
  it("zeigt den eingestellten Wert so, dass er sich wieder lesen lässt", () => {
    expect(limitText(0)).toBe("");
    expect(limitText(3.5 * MB)).toBe("3,5");
    expect(limitText(5 * MB)).toBe("5");
    expect(parseLimit(limitText(1500 * MB))).toBe(1500 * MB);
  });
});

describe("eta", () => {
  it("wählt passende Einheit", () => {
    expect(eta(100, 10)).toBe("10 s");
    expect(eta(600, 1)).toBe("10 min");
    expect(eta(5400, 1)).toBe("1 h 30 min");
    expect(eta(100, 0)).toBe("");
  });
});

describe("percent", () => {
  it("begrenzt auf 100", () => {
    expect(percent(50, 200)).toBe(25);
    expect(percent(300, 200)).toBe(100);
    expect(percent(5, null)).toBe(0);
  });
});

describe("kindOf", () => {
  it.each([
    ["Film.2026.1080p.mkv", "video"],
    ["song.FLAC", "audio"],
    ["backup.part3.rar", "archive"],
    ["archiv.r01", "archive"],
    ["archiv.s00", "archive"],
    ["archiv.z01", "archive"],
    ["setup-x64.exe", "program"],
    ["Rechnung.pdf", "document"],
    ["foto.heic", "image"],
    ["README", "other"],
  ])("%s -> %s", (name, kind) => {
    expect(kindOf(name)).toBe(kind);
  });
});

describe("extractUrls", () => {
  it("findet Links in Fließtext, entfernt Satzzeichen und Duplikate", () => {
    const text = `Hier (https://a.org/x.zip), dann https://b.org/y?z=1. Nochmal https://a.org/x.zip
      und magnet:?xt=urn:btih:abc&dn=Linux sowie ftp://f.org/file.iso!`;
    expect(extractUrls(text)).toEqual([
      "https://a.org/x.zip",
      "https://b.org/y?z=1",
      "magnet:?xt=urn:btih:abc&dn=Linux",
      "ftp://f.org/file.iso",
    ]);
  });
});
