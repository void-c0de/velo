// GSAP-Helfer. Respektiert "Bewegung reduzieren" in Windows.

import gsap from "gsap";
import { Flip } from "gsap/Flip";

gsap.registerPlugin(Flip);

export const reduced = () =>
  typeof matchMedia !== "undefined" && matchMedia("(prefers-reduced-motion: reduce)").matches;

if (reduced()) gsap.globalTimeline.timeScale(20);

export { gsap, Flip };

/** Svelte-Action: Element gleitet beim Erscheinen herein. */
export function enter(node: HTMLElement, opts: { delay?: number; y?: number } = {}) {
  gsap.from(node, {
    y: opts.y ?? 10,
    opacity: 0,
    scale: 0.985,
    duration: 0.45,
    delay: opts.delay ?? 0,
    ease: "power3.out",
    clearProps: "transform,opacity",
  });
}

/** Kurzer "Pop" für Erfolgsmomente (Haken, Zähler). */
export function pop(el: Element | null) {
  if (!el) return;
  gsap.fromTo(el, { scale: 0.4, opacity: 0 }, { scale: 1, opacity: 1, duration: 0.6, ease: "back.out(3)" });
}

/** Lichtstreif über eine fertige Zeile. */
export function shine(el: Element | null) {
  if (!el) return;
  gsap.fromTo(
    el,
    { xPercent: -100, opacity: 0.9 },
    { xPercent: 100, opacity: 0, duration: 1.1, ease: "power2.inOut" },
  );
}
