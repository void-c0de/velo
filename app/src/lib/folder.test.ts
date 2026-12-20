import { describe, expect, it } from "vitest";
import { parseFolder } from "./folder";

const path = (s: string) => {
  const r = parseFolder(s);
  return "path" in r ? r.path : null;
};

describe("parseFolder", () => {
  it("nimmt Laufwerke und Freigaben an", () => {
    expect(path("D:\\Filme")).toBe("D:\\Filme");
    expect(path("D:\\Meine Größe\\Üben 2")).toBe("D:\\Meine Größe\\Üben 2");
    expect(path("\\\\nas\\Medien")).toBe("\\\\nas\\Medien");
    expect(path("\\\\192.168.1.5\\Medien\\Filme")).toBe("\\\\192.168.1.5\\Medien\\Filme");
  });
  it("räumt Leerzeichen, Anführungszeichen und Schrägstriche auf", () => {
    expect(path('  "D:\\Filme"  ')).toBe("D:\\Filme");
    expect(path("\" D:/Filme//Neu/ \"")).toBe("D:\\Filme\\Neu");
    expect(path("\\\\nas\\Medien\\")).toBe("\\\\nas\\Medien");
  });
  it("das Laufwerk selbst behält seinen Schrägstrich", () => {
    expect(path("E:\\")).toBe("E:\\");
    expect(path("E:")).toBe("E:\\");
  });
  it("lehnt relative und fremde Pfade ab", () => {
    for (const s of ["Filme", "..\\Filme", "\\Filme", "D:Filme", "\\\\nas", "\\\\nas\\", "/home/x", "https://x.test/a", "%USERPROFILE%\\Downloads", "\\\\?\\D:\\Filme", "\\\\.\\D:"]) {
      expect(parseFolder(s), s).toHaveProperty("error");
    }
  });
  it("lehnt verbotene Zeichen und leere Eingaben ab", () => {
    for (const s of ["", '""', "D:\\a|b", "D:\\a?b", "D:\\a:b", 'D:\\a"b', "D:\\a\nb"]) {
      expect(parseFolder(s), JSON.stringify(s)).toHaveProperty("error");
    }
  });
});
