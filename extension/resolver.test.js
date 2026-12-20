import { describe, expect, it } from "vitest";
import "./resolver.js";

const { pickButton, waitSeconds, isAvoided } = globalThis.__veloResolverLogic;

/** Beschreibung eines sichtbaren Knopfs, wie resolver.js sie aus der Seite liest. */
const el = (o) => ({ text: "", hint: "", href: "", tag: "button", w: 180, h: 44, disabled: false, sameSite: true, clicks: 0, inForm: false, ...o });
const picked = (list) => pickButton(list)?.text ?? null;

describe("pickButton", () => {
  it("findet den Download-Knopf in mehreren Sprachen", () => {
    for (const text of ["Download", "Free Download", "Herunterladen", "Télécharger", "Descargar", "Скачать", "下载", "İndir", "Get link", "Create download link", "Slow download"]) {
      expect(picked([el({ text: "Start" }), el({ text }), el({ text: "Teilen" })]), text).toBe(text);
    }
  });
  it("nimmt kostenlos statt Premium", () => {
    expect(picked([el({ text: "Premium Download", w: 400 }), el({ text: "Free download" })])).toBe("Free download");
    expect(picked([el({ text: "Download now", href: "https://h.example/premium" }), el({ text: "Download" })])).toBe("Download");
    expect(picked([el({ text: "Premium Download" })])).toBe(null);
  });
  it("meidet Werbung, Anmeldung und Apps", () => {
    expect(picked([el({ text: "DOWNLOAD", tag: "a", href: "https://ads.example/x", sameSite: false, w: 600, h: 120 }), el({ text: "Download file" })])).toBe("Download file");
    for (const text of ["Login to download", "Register", "Download our app", "Download extension", "How to download", "Report download", "Download history"]) {
      expect(picked([el({ text })]), text).toBe(null);
    }
  });
  it("fremder Link nur, wenn er auf eine Datei zeigt", () => {
    expect(picked([el({ text: "Download", tag: "a", href: "https://cdn.example/a.rar", sameSite: false })])).toBe("Download");
    expect(picked([el({ text: "Download", tag: "a", href: "https://ads.example/", sameSite: false })])).toBe(null);
  });
  it("Kennung oder Klasse reicht, wenn der Text nichts sagt", () => {
    expect(picked([el({ text: "Weiter", hint: "btn downloadbtn" }), el({ text: "Zurück" })])).toBe("Weiter");
  });
  it("gesperrte, winzige und schon oft geklickte Knöpfe nicht", () => {
    expect(picked([el({ text: "Download", disabled: true })])).toBe(null);
    expect(picked([el({ text: "Download", w: 3, h: 3 })])).toBe(null);
    expect(picked([el({ text: "Download", clicks: 3 })])).toBe(null);
    expect(picked([el({ text: "Download", clicks: 1 }), el({ text: "Download file" })])).toBe("Download file");
  });
  it("wartet, solange der Knopf herunterzählt", () => {
    expect(picked([el({ text: "Download in 12 seconds" })])).toBe(null);
    expect(picked([el({ text: "Please wait 5" })])).toBe(null);
  });
  it("feste Zeitangabe auf dem Knopf ist kein Countdown", () => {
    const text = "Free download 5 second wait, standard speed";
    const premium = el({ text: "Download now Premium from $5.00/month" });
    expect(picked([el({ text }), premium])).toBe(text);
    // unbekannte Formulierung: erst klicken, wenn die Zahl sichtbar stillsteht
    expect(picked([el({ text: "Download in 5 seconds", still: 1000 })])).toBe(null);
    expect(picked([el({ text: "Download in 5 seconds", still: 4000 })])).toBe("Download in 5 seconds");
  });
  it("löscht und bricht nie ab, auch wenn der eigentliche Knopf schon geklickt ist", () => {
    for (const text of ["Delete download", "Download löschen", "Remove download", "Cancel download", "Download abbrechen", "Download entfernen", "Supprimer le téléchargement", "Eliminar descarga"]) {
      expect(picked([el({ text })]), text).toBe(null);
      expect(picked([el({ text: "Download", clicks: 1 }), el({ text })]), text).toBe("Download");
    }
    expect(picked([el({ text: "Download", hint: "btn-delete" })])).toBe(null);
    expect(picked([el({ text: "Download Cancel.Culture.zip" })])).toBe("Download Cancel.Culture.zip");
  });
  it("Captcha-Feld ist nie ein Ziel", () => {
    expect(picked([el({ text: "Verify you are human" }), el({ text: "I'm not a robot", hint: "recaptcha download" })])).toBe(null);
  });
});

describe("waitSeconds", () => {
  it("liest Countdowns", () => {
    expect(waitSeconds("Download in 12 seconds")).toBe(12);
    expect(waitSeconds("Please wait 5")).toBe(5);
    expect(waitSeconds("Bitte warten: 30 Sek.")).toBe(30);
    expect(waitSeconds("Starting in 4 s Starts by itself")).toBe(4);
    expect(waitSeconds("Download (1.2 GB)")).toBe(0);
    expect(waitSeconds("Download part 2")).toBe(0);
    expect(waitSeconds("Download")).toBe(0);
  });
});

describe("isAvoided", () => {
  it("Dateiname mit Reizwort sperrt den Knopf nicht", () => {
    expect(isAvoided("Premium kaufen")).toBe(true);
    expect(isAvoided("Download Login.Manager.zip")).toBe(false);
  });
});
