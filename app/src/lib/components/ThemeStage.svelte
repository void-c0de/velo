<script module lang="ts">
  // Nach einem Neustart des Grafiktreibers kommt das Glas von selbst wieder. Klappt es öfter nicht, bleibt es aus.
  const WAIT = [1500, 5000, 20000];
  let failed = 0;
</script>

<script lang="ts">
  // Leinwand hinter der ganzen Oberfläche: misst die Scheiben aus und lässt den Glas-Zeichner laufen.
  import { untrack } from "svelte";
  import { dl } from "$lib/downloads.svelte";
  import { report } from "$lib/errors";
  import { reduced } from "$lib/motion";
  import { follow } from "$lib/themes/backdrop.svelte";
  import type { Look } from "$lib/themes/glass";
  import { pace, Stage, type Pane } from "$lib/themes/stage";
  import { theme } from "$lib/themes/theme.svelte";

  let { look }: { look: Look } = $props();
  let canvas: HTMLCanvasElement;
  let stage = $state.raw<Stage>();

  function measure(panes: Look["panes"]): Pane[] {
    const out: Pane[] = [];
    for (const [selector, kind] of panes)
      for (const el of document.querySelectorAll<HTMLElement>(selector)) {
        const r = el.getBoundingClientRect();
        if (r.width < 4 || r.height < 4) continue;
        out.push({ x: r.x, y: r.y, w: r.width, h: r.height, r: parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0, kind });
      }
    return out;
  }

  $effect(() => {
    let raf = 0;
    let timer: ReturnType<typeof setTimeout> | undefined;
    let s: Stage | undefined;
    /** Deckende Flächen statt Glas, später ein neuer Versuch */
    const giveUp = (e: unknown) => {
      cancelAnimationFrame(raf);
      clearTimeout(timer);
      void report(e);
      const wait = WAIT[failed++];
      theme.withoutStage();
      if (wait) setTimeout(() => theme.withoutStage(false), wait);
    };
    try {
      s = new Stage(canvas);
    } catch (e) {
      // Gleich beim ersten Mal: kein WebGL auf diesem PC. Später startet nur der Grafiktreiber noch.
      if (!failed) failed = WAIT.length;
      giveUp(e);
      return;
    }
    const it = s;
    it.look = untrack(() => look);
    stage = it;

    let known = "";
    let last = 0;
    let awake = 0;
    let focused = document.hasFocus();
    const loop = (now: number) => {
      raf = 0;
      const { fps, speed } = pace(theme.settings.motion, { focused, hidden: document.hidden, reduced: reduced() });
      if (!fps) return; // sichtbar geht es über visibilitychange weiter
      it.speed = speed;
      // Etwas Luft, sonst fällt bei 60 Hz jedes zweite Bild aus
      const due = last + 1000 / fps - 4;
      if (now < due) return next(due - now);
      last = now;
      try {
        it.size(innerWidth, innerHeight, devicePixelRatio || 1);
        const panes = measure(look.panes);
        const key = panes.map((p) => [p.x, p.y, p.w, p.h, p.r].map((v) => Math.round(v * 2)).join()).join(";");
        if (key !== known) {
          known = key;
          awake = now + 400;
          it.panes = panes;
          it.touch();
        }
        // 40 MB/s sind schon ordentlich, 120 volle Kraft
        it.energy = Math.min(1, dl.totalSpeed / 120e6);
        if (it.frame(now)) awake = Math.max(awake, now + 100);
      } catch (e) {
        return giveUp(e);
      }
      // In Ruhe reicht es, zehnmal pro Sekunde nach den Scheiben zu sehen
      next(now < awake ? 0 : 100);
    };
    const next = (wait: number) => {
      clearTimeout(timer);
      if (wait < 12) raf ||= requestAnimationFrame(loop);
      else timer = setTimeout(() => (raf ||= requestAnimationFrame(loop)), wait - 8);
    };
    const wake = () => {
      awake = performance.now() + 900;
      if (!raf) next(0);
    };
    it.wake = wake;
    wake();

    const move = (e: PointerEvent) => {
      it.mouse = { x: e.clientX, y: e.clientY };
      if (it.speed && awake < performance.now()) wake();
    };
    const focus = () => ((focused = true), wake());
    const blur = () => (focused = false);
    const lost = (e: Event) => {
      e.preventDefault();
      giveUp(new Error("Die Grafikkarte hat die Leinwand verworfen"));
    };
    const wakers = ["pointerdown", "keydown", "resize"] as const;
    for (const w of wakers) addEventListener(w, wake, { passive: true });
    addEventListener("pointermove", move, { passive: true });
    addEventListener("focus", focus);
    addEventListener("blur", blur);
    document.addEventListener("visibilitychange", wake);
    canvas.addEventListener("webglcontextlost", lost);
    // Für die Vorschau, auch wenn sie erst später zuhört
    if (import.meta.env.DEV) Object.assign(canvas, { stage: it });
    window.dispatchEvent(new CustomEvent("velo-stage", { detail: it }));
    return () => {
      cancelAnimationFrame(raf);
      clearTimeout(timer);
      it.wake = () => {};
      for (const w of wakers) removeEventListener(w, wake);
      removeEventListener("pointermove", move);
      removeEventListener("focus", focus);
      removeEventListener("blur", blur);
      document.removeEventListener("visibilitychange", wake);
      canvas.removeEventListener("webglcontextlost", lost);
      it.free();
      stage = undefined;
      window.dispatchEvent(new CustomEvent("velo-stage", { detail: null }));
    };
  });

  $effect(() => {
    void theme.settings.motion;
    if (stage) stage.look = look;
  });

  const picture = $derived(look.picture);
  $effect(() => {
    if (!stage || !picture) return;
    return follow(stage, () => devicePixelRatio || 1);
  });
</script>

<canvas bind:this={canvas} class="stage" aria-hidden="true"></canvas>

<style>
  .stage {
    position: fixed;
    inset: 0;
    z-index: -1;
    width: 100vw;
    height: 100vh;
    pointer-events: none;
  }
</style>
