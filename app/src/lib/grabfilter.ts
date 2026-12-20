// Was der LinkGrabber zeigt: echte Downloads zuerst, normale Webseiten nur auf Wunsch.

import type { GrabLink, GrabPackage, LinkKind } from "./types";

/** Webseiten ausblenden? Nicht, wenn am Ende nur Webseiten uebrig sind. */
export function hidePages(rows: { kind: LinkKind; done: boolean }[], showPages: boolean): boolean {
  return !showPages && rows.some((r) => r.kind !== "page" || !r.done);
}

/** Pakete mit ihren Links, ohne bekannte und doppelte Adressen. */
export function onlyNew(links: GrabLink[], packages: GrabPackage[], known: Set<string>): { name: string; links: GrabLink[] }[] {
  const seen = new Set(known);
  return packages
    .map((p) => ({
      name: p.name,
      links: p.members.map((i) => links[i]).filter((l) => !seen.has(l.url) && !!seen.add(l.url)),
    }))
    .filter((p) => p.links.length > 0);
}

/** Wahrscheinliche Downloads zuerst pruefen (bekannte Art oder Dateiname). */
export function checkOrder<T extends { kind: LinkKind; name: string | null }>(links: T[]): T[] {
  const likely = (l: T) => l.kind !== "page" || /\.[a-z0-9]{2,4}$/i.test(l.name ?? "");
  return [...links.filter(likely), ...links.filter((l) => !likely(l))];
}
