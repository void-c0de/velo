import { tr } from "./i18n.svelte";

/**
 * Eingetippten oder eingefügten Zielordner prüfen. Nur absolute Windows-Pfade:
 * Laufwerk oder `\\Server\Freigabe`. Ob es den Ordner gibt, weiß nur das Backend.
 */
export function parseFolder(input: string): { path: string } | { error: string } {
  // Windows setzt bei „Als Pfad kopieren“ Anführungszeichen darum
  const text = input.trim().replace(/^"(.*)"$/s, "$1").trim().replaceAll("/", "\\");
  if (!text) return { error: tr("Gib einen Ordner an.") };
  const [, root, rest] = text.match(/^([a-z]:(?=\\|$)|\\\\[^\\]+\\+[^\\]+)(.*)$/is) ?? [];
  if (!root) return { error: tr("Gib den ganzen Pfad an, zum Beispiel D:\\Downloads oder \\\\Server\\Freigabe.") };
  const names = rest.split("\\").filter(Boolean);
  const share = root.startsWith("\\\\") ? root.slice(2) : "";
  // Auch \\?\ und \\.\ fallen hier heraus: das sind Geräte, keine Freigaben
  if (/[<>:"|?*\x00-\x1f]/.test(names.join("") + share) || /^\.\\/.test(share)) {
    return { error: tr('Der Pfad enthält Zeichen, die Windows nicht erlaubt: < > : " | ? *') };
  }
  const base = share ? `\\\\${share.replace(/\\+/g, "\\")}` : root;
  return { path: names.length ? `${base}\\${names.join("\\")}` : share ? base : `${base}\\` };
}
