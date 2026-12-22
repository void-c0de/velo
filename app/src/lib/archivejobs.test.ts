// Zeichnet die Archive über der Liste und das Fenster. Ohne Browser, deshalb nur das fertige HTML.
import { render } from "svelte/server";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { ArchiveJob, Item } from "./types";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: async () => null }));
vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => {} }));
vi.stubGlobal("matchMedia", () => ({ matches: false }));

const { default: ArchiveJobs } = await import("./components/ArchiveJobs.svelte");
const { default: ArchiveDialog } = await import("./components/ArchiveDialog.svelte");
const { dl } = await import("./downloads.svelte");
const { i18n } = await import("./i18n.svelte");

const job = (key: number, status: ArchiveJob["status"], x: Partial<ArchiveJob> = {}): ArchiveJob => ({
  key, id: key, name: `${key}.zip`, status, percent: 0, error: null, folder: null, note: null, ...x,
});
const html = (c: typeof ArchiveJobs | typeof ArchiveDialog) => render(c as typeof ArchiveJobs).body.replace(/<!--.*?-->/gs, "");
const text = (h: string) => h.replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim();
/** Knöpfe mit sichtbarem Text, sonst mit ihrem Namen */
const buttons = (h: string) => [...h.matchAll(/<button([^>]*)>(.*?)<\/button>/gs)].map((m) => text(m[2]) || m[1].match(/aria-label="([^"]*)"/)![1]);

describe("Archive über der Liste", () => {
  afterEach(() => {
    dl.archiveJobs = [];
    dl.stopping = [];
    dl.archiveOffers = [];
    dl.items = [];
    i18n.lang = "de";
  });

  it("ohne Aufträge ist nichts da", () => {
    expect(text(html(ArchiveJobs))).toBe("");
  });

  it("jeder Zustand hat seine Knöpfe", () => {
    const of = (j: ArchiveJob) => ((dl.archiveJobs = [j]), buttons(html(ArchiveJobs)));
    expect(of(job(1, "offered"))).toEqual(["Entpacken", "1.zip ausblenden"]);
    expect(of(job(1, "waiting"))).toEqual(["1.zip nicht entpacken"]);
    expect(of(job(1, "running", { percent: 42 }))).toEqual(["Abbrechen"]);
    expect(of(job(1, "cleaning"))).toEqual([]);
    expect(of(job(1, "password"))).toEqual(["Eingeben", "1.zip ausblenden"]);
    expect(of(job(1, "problem"))).toEqual(["Ansehen", "1.zip ausblenden"]);
    expect(of(job(1, "problem", { error: "Platte voll" }))).toEqual(["Ansehen", "Erneut", "1.zip ausblenden"]);
    expect(of(job(1, "done", { folder: "D:\\a" }))).toEqual(["Ordner öffnen", "1.zip ausblenden"]);
  });

  it("Fortschritt: Balken und Prozente, vorgelesen wird nur der Zustand", () => {
    dl.archiveJobs = [job(1, "running", { percent: 42 })];
    const h = html(ArchiveJobs);
    expect(h).toMatch(/role="progressbar"[^>]*aria-valuenow="42"/);
    expect(text(h)).toContain("42 %");
    expect(h.match(/aria-live="polite"[^>]*>([^<]*)</)![1]).toBe("Wird entpackt …");
    dl.stopping = [1];
    expect(text(html(ArchiveJobs))).toContain("Wird abgebrochen …");
    expect(html(ArchiveJobs)).toMatch(/<button[^>]*disabled/);
  });

  it("höchstens vier Zeilen, Wichtiges zuerst, Knöpfe für alle erst ab zwei", () => {
    dl.archiveJobs = [job(1, "done"), job(2, "offered"), job(3, "running"), job(4, "offered"), job(5, "waiting"), job(6, "password")];
    let t = text(html(ArchiveJobs));
    for (const s of ["Archive · 6", "Alle entpacken", "Alle ausblenden", "und 2 weitere", "6.zip", "3.zip", "2.zip", "4.zip"]) expect(t).toContain(s);
    for (const s of ["1.zip", "5.zip"]) expect(t).not.toContain(s);
    // Auch an die übrigen kommt man heran
    expect(buttons(html(ArchiveJobs))).toContain("und 2 weitere");
    expect(html(ArchiveJobs)).toMatch(/<button[^>]*aria-expanded="false"/);
    dl.archiveJobs = [job(2, "offered"), job(3, "running"), job(5, "waiting")];
    t = text(html(ArchiveJobs));
    for (const s of ["Alle entpacken", "Alle ausblenden"]) expect(t).not.toContain(s);
  });

  it("lange Meldungen stehen ganz im Hinweistext", () => {
    const error = "Zu wenig Platz auf D: zum Entpacken (es fehlen 1.5 GB)";
    dl.archiveJobs = [job(1, "problem", { error })];
    expect(html(ArchiveJobs)).toContain(`title="${error}"`);
    i18n.lang = "en";
    expect(text(html(ArchiveJobs))).toContain("Not enough space on D: to extract (1.5 GB short)");
  });

  it("das Fenster sagt, warum ein Passwort nötig ist oder was nicht ging", () => {
    const zip: Item = { id: 1, url: "", filename: "1.zip", path: "D:\\1.zip", size: 1, done: 1, state: "done", error: null, resumable: true, category: null, created_at: 0 };
    dl.items = [zip];
    dl.archiveJobs = [job(1, "password")];
    dl.offerArchive(zip);
    // Gemerkt ist hier keines
    expect(text(html(ArchiveDialog))).toContain("Das Archiv ist mit einem Passwort geschützt.");
    expect(buttons(html(ArchiveDialog))).toEqual(["Anzeigen", "Schließen", "Prüfen", "Entpacken"]);
    dl.archiveJobs = [job(1, "password", { error: "Das Passwort ist falsch oder das Archiv ist beschädigt." })];
    expect(text(html(ArchiveDialog))).toContain("Das Passwort ist falsch oder das Archiv ist beschädigt.");
    expect(text(html(ArchiveDialog))).not.toContain("optional");
    dl.archiveJobs = [job(1, "problem", { error: "Platte voll" })];
    expect(text(html(ArchiveDialog))).toContain("Platte voll");
    expect(text(html(ArchiveDialog))).toContain("Passwort (optional)");
    dl.archiveJobs = [];
    expect(text(html(ArchiveDialog))).not.toContain("Platte voll");
  });
});
