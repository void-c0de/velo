// Merkt sich das rechts angeklickte Element, damit "Mit Velo laden" auch auf Knoepfen und
// JavaScript-Links funktioniert. Liest und sendet sonst nichts.
document.addEventListener(
  "contextmenu",
  (e) => {
    const t = e.composedPath?.()[0] ?? e.target;
    globalThis.__veloTarget = t?.nodeType === 1 ? t : t?.parentElement;
  },
  true,
);
