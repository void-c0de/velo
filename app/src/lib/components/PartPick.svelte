<script lang="ts">
  // Teil antippen: Das Teil unter dem Zeiger bekommt Rahmen und Namen, ein Klick wählt seinen Baustein.
  // Alle Ereignisse werden ganz außen abgefangen, damit nichts pausiert, gelöscht oder geschlossen wird.
  import { inField, isTyping, onButton } from "$lib/focus";
  import { tr } from "$lib/i18n.svelte";
  import { IGNORE, partOf, PARTS, type Part } from "$lib/themes/parts";
  import { pick } from "$lib/themes/pick.svelte";

  /** So nah am Balken reicht: Er ist nur wenige Pixel hoch */
  const NEAR = 7;
  /** So lange nach dem Antippen geht noch nichts durch: der Klick selbst und ein zweiter vom Doppelklick */
  const AFTER = 450;
  const BAR = PARTS.find((p) => p.block === "bar")!;
  const MOUSE = ["pointerdown", "pointerup", "mousedown", "mouseup", "click", "dblclick", "auxclick", "contextmenu", "dragstart"];
  const KEYS = ["keydown", "keyup", "paste", "cut", "submit"];

  let box = $state.raw<{ x: number; y: number; w: number; h: number; r: string; part: Part } | null>(null);
  let at: { x: number; y: number } | null = null;
  let down = false;
  let until = 0;

  /**
   * Darf durch: alles mit der Maus in der Leiste. Von den Tasten dort nur, was ihre Felder und Knöpfe
   * selbst brauchen, denn Entf träfe sonst den markierten Download.
   */
  function passes(e: Event) {
    if (e instanceof KeyboardEvent && e.key === "Tab") return true;
    if (!(e.target instanceof Element && e.target.closest(IGNORE))) return false;
    if (MOUSE.includes(e.type) || e.type === "submit" || isTyping(e)) return true;
    if (!(e instanceof KeyboardEvent) || e.ctrlKey || e.altKey || e.metaKey) return false;
    return inField(e) || (onButton(e) && (e.key === "Enter" || e.key === " "));
  }

  function find(x: number, y: number) {
    const under = document.elementFromPoint(x, y);
    const hit = under && partOf(under);
    if (hit?.part.block !== "row") return hit;
    const bar = hit.el.querySelector(BAR.selector);
    const r = bar?.getBoundingClientRect();
    return bar && r && x >= r.left && x <= r.right && y >= r.top - NEAR && y <= r.bottom + NEAR ? { part: BAR, el: bar } : hit;
  }

  function guard(e: Event) {
    if (!pick.active && performance.now() > until) return;
    if (e.type === "keydown" && (e as KeyboardEvent).key === "Escape" && pick.active) pick.stop();
    else if (passes(e)) return;
    e.preventDefault();
    e.stopImmediatePropagation();
    if (!pick.active || !(e instanceof PointerEvent) || e.button !== 0) return;
    // Gesperrte Knöpfe melden keinen Klick, das Loslassen aber schon
    if (e.type === "pointerdown") down = true;
    else if (e.type === "pointerup" && down) {
      down = false;
      const hit = find(e.clientX, e.clientY);
      if (!hit) return;
      until = performance.now() + AFTER;
      pick.take(hit.part.block);
    }
  }

  // Immer angemeldet: So steht der Wächter vor allen anderen, und der Klick nach dem Antippen kommt auch
  // dann nicht durch, wenn die Leiste den Modus gleich beendet
  $effect(() => {
    const all = [...MOUSE, ...KEYS];
    for (const type of all) window.addEventListener(type, guard, true);
    return () => {
      for (const type of all) window.removeEventListener(type, guard, true);
    };
  });

  // Solange der Modus läuft, folgt der Rahmen jedem Bild: Listen rollen, Knöpfe gleiten herein
  $effect(() => {
    if (!pick.active) return;
    document.documentElement.dataset.picking = "";
    const move = (e: PointerEvent) => (at = { x: e.clientX, y: e.clientY });
    const leave = () => (at = null);
    window.addEventListener("pointermove", move, true);
    document.documentElement.addEventListener("pointerleave", leave);
    let frame = requestAnimationFrame(function follow() {
      frame = requestAnimationFrame(follow);
      const hit = at && find(at.x, at.y);
      if (!hit) {
        if (box) box = null;
        return;
      }
      const scene = hit.part.block === "scene";
      const r = scene ? new DOMRect(0, 0, innerWidth, innerHeight) : hit.el.getBoundingClientRect();
      const gap = scene ? -5 : 3;
      const css = getComputedStyle(scene ? document.documentElement : hit.el);
      const radius = scene ? css.getPropertyValue("--window-radius") || "8px" : css.borderTopLeftRadius;
      const next = { x: r.x - gap, y: r.y - gap, w: r.width + 2 * gap, h: r.height + 2 * gap, r: `max(3px, calc(${radius} + ${gap}px))`, part: hit.part };
      if (!box || box.part !== next.part || box.x !== next.x || box.y !== next.y || box.w !== next.w || box.h !== next.h || box.r !== next.r) box = next;
    });
    return () => {
      cancelAnimationFrame(frame);
      window.removeEventListener("pointermove", move, true);
      document.documentElement.removeEventListener("pointerleave", leave);
      delete document.documentElement.dataset.picking;
      box = null;
      down = false;
    };
  });
</script>

{#if box}
  {@const above = box.y > 30}
  <div class="frame" style:transform="translate({box.x}px, {box.y}px)" style:width="{box.w}px" style:height="{box.h}px" style:border-radius={box.r} aria-hidden="true">
    <span class="name" class:above class:inside={!above && box.h > 60} class:end={box.x + 160 > innerWidth}>{tr(box.part.label)}</span>
  </div>
{/if}

<style>
  .frame {
    position: fixed;
    z-index: 80;
    left: 0;
    top: 0;
    pointer-events: none;
    border: 2px solid var(--accent);
    background: color-mix(in srgb, var(--accent) 12%, transparent);
    /* dunkler Saum, damit der Rahmen auch auf hellen Flächen steht */
    box-shadow: 0 0 0 1px rgba(0, 0, 0, 0.35), 0 0 22px color-mix(in srgb, var(--accent) 45%, transparent);
    transition: transform 140ms cubic-bezier(0.22, 1, 0.36, 1), width 140ms cubic-bezier(0.22, 1, 0.36, 1), height 140ms cubic-bezier(0.22, 1, 0.36, 1);
    animation: show 120ms ease-out;
  }
  .name {
    position: absolute;
    left: -2px;
    top: calc(100% + 5px);
    padding: 3px 9px;
    border-radius: 7px;
    background: var(--accent);
    color: var(--on-accent);
    font-size: 12px;
    font-weight: 600;
    line-height: 16px;
    white-space: nowrap;
    box-shadow: 0 2px 10px rgba(0, 0, 0, 0.35);
  }
  .name.above {
    top: auto;
    bottom: calc(100% + 5px);
  }
  .name.inside {
    left: 50%;
    top: 10px;
    translate: -50% 0;
  }
  .name.end:not(.inside) {
    left: auto;
    right: -2px;
  }
  @keyframes show {
    from {
      opacity: 0;
    }
  }
  @media (prefers-reduced-motion: reduce) {
    .frame {
      transition: none;
      animation: none;
    }
  }
  :global(html[data-picking] body *:not([data-pick-ignore], [data-pick-ignore] *)) {
    cursor: crosshair !important;
  }
</style>
