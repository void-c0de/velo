import { describe, expect, it } from "vitest";
import { capToasts, describeAdded, describeBatch, describeFailed, describeFinished, describeNotRemoved } from "./notices";

const NONE = { new: 0, resumed: 0, already: 0, browser: 0, errors: [] as string[] };

describe("describeAdded", () => {
  it("einzelner Download nennt den Namen", () => {
    expect(describeAdded([{ name: "a.zip", how: "already" }])).toEqual({ kind: "info", text: "Schon geladen oder in der Liste: a.zip" });
    expect(describeAdded([{ name: "a.zip", how: "resumed" }])).toEqual({ kind: "success", text: "Wird fortgesetzt: a.zip" });
    expect(describeAdded([{ name: "a.zip", how: "new" }])).toEqual({ kind: "success", text: "Hinzugefügt: a.zip" });
    expect(describeAdded([{ name: "a.zip", how: "new" }], true)?.text).toBe("Vom Browser übernommen: a.zip");
  });
  it("mehrere werden gezählt statt aufgelistet", () => {
    const list = [
      { name: "a", how: "new" as const },
      { name: "b", how: "new" as const },
      { name: "c", how: "already" as const },
    ];
    expect(describeAdded(list, true)).toEqual({ kind: "success", text: "Vom Browser: 2 hinzugefügt, 1 schon vorhanden" });
  });
  it("nichts hinzugefügt ergibt keine Meldung", () => {
    expect(describeAdded([])).toBeNull();
  });
});

describe("describeBatch", () => {
  it("fasst alle Ergebnisse in einer Meldung zusammen", () => {
    expect(describeBatch({ ...NONE, new: 12, resumed: 3, already: 5 })).toEqual({
      kind: "success",
      text: "12 hinzugefügt, 3 fortgesetzt, 5 schon vorhanden",
    });
  });
  it("nur schon vorhandene sind ein Hinweis, kein Erfolg", () => {
    expect(describeBatch({ ...NONE, already: 2 })).toEqual({ kind: "info", text: "2 schon vorhanden" });
  });
  it("Fehler stehen mit dem ersten Grund dabei", () => {
    expect(describeBatch({ ...NONE, new: 1, browser: 1, errors: ["x: weg", "y: weg"] })).toEqual({
      kind: "error",
      text: "1 hinzugefügt, 1 über den Browser, 2 fehlgeschlagen. x: weg",
    });
  });
  it("leer ergibt keine Meldung", () => {
    expect(describeBatch(NONE)).toBeNull();
  });
});

describe("fertig und fehlgeschlagen", () => {
  it("einzeln mit Namen, mehrere gezählt", () => {
    expect(describeFinished(["a.zip"]).text).toBe("Fertig: a.zip");
    expect(describeFinished(["a.zip", "b.zip"]).text).toBe("2 Downloads fertig, zuletzt b.zip");
    expect(describeFailed([{ name: "a", error: "404" }]).text).toBe("a: 404");
    expect(describeFailed([{ name: "a", error: "404" }, { name: "b", error: "500" }]).text).toBe("2 Downloads fehlgeschlagen, zuletzt b: 500");
  });
});

describe("describeNotRemoved", () => {
  it("nennt den Grund, mehrere gezählt", () => {
    expect(describeNotRemoved([{ name: "a", reason: "in Benutzung" }])).toEqual({ kind: "error", text: "Nicht entfernt: a. in Benutzung" });
    expect(describeNotRemoved([{ name: "a", reason: "x" }, { name: "b", reason: "gesperrt" }]).text).toBe("2 Einträge nicht entfernt, zuletzt b. gesperrt");
  });
});

describe("capToasts", () => {
  it("behält nur die neuesten", () => {
    expect(capToasts([1, 2, 3, 4, 5], 3)).toEqual([3, 4, 5]);
    expect(capToasts([1], 3)).toEqual([1]);
  });
});
