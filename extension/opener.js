// Laeuft nur in Tabs, die Velo geoeffnet hat, im Kontext der Seite. Pop-ups wuerde der Browser
// hier sperren, weil kein Mensch geklickt hat. Ihre Adresse geht stattdessen an resolver.js:
// Dateien laedt der Tab selbst, Werbung wird gar nicht erst geoeffnet.
(() => {
  const original = window.open;
  if (original.velo) return;
  let manual = false;
  const go = (u) => {
    try {
      const url = new URL(String(u), location.href).href;
      if (/^https?:/i.test(url)) document.dispatchEvent(new CustomEvent("velo-open", { detail: url }));
    } catch {
      // keine Adresse
    }
  };
  const open = (u, ...rest) => {
    // Der Nutzer ist dran und hat wirklich geklickt: sein Pop-up gehoert ihm
    if (manual && navigator.userActivation?.isActive) return original.call(window, u, ...rest);
    if (u) go(u);
    const target = { assign: go, replace: go, toString: () => String(u || "about:blank") };
    Object.defineProperty(target, "href", { get: () => String(u || "about:blank"), set: go });
    const win = { closed: false, opener: null, focus() {}, blur() {}, postMessage() {}, close() { win.closed = true; } };
    Object.defineProperty(win, "location", { get: () => target, set: go });
    return win;
  };
  open.velo = true;
  window.open = open;
  // Meldungen von resolver.js: Nutzer muss selbst klicken, Auftrag vorbei
  document.addEventListener("velo-manual", () => {
    manual = true;
  });
  document.addEventListener("velo-close", () => {
    if (window.open === open) window.open = original;
  });
})();
