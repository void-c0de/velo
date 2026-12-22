<script lang="ts">
  // Leinwand hinter der ganzen Oberfläche: misst die Scheiben aus und lässt den Glas-Zeichner laufen.
  import { dl } from "$lib/downloads.svelte";
  import { reduced } from "$lib/motion";
  import type { Look } from "$lib/themes/looks";
  import { Stage, type Pane } from "$lib/themes/stage";

  let { look }: { look: Look } = $props();
  let canvas: HTMLCanvasElement;
  let stage: Stage | undefined;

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
    const s = (stage = new Stage(canvas));
    let raf = 0;
    let known = "";
    const loop = (now: number) => {
      raf = requestAnimationFrame(loop);
      if (document.hidden) return;
      s.size(innerWidth, innerHeight, devicePixelRatio || 1);
      const panes = measure(look.panes);
      const key = panes.map((p) => `${p.x | 0},${p.y | 0},${p.w | 0},${p.h | 0},${p.r}`).join(";");
      if (key !== known) {
        known = key;
        s.panes = panes;
        s.touch();
      }
      // 40 MB/s sind schon ordentlich, 120 volle Kraft
      s.energy = Math.min(1, dl.totalSpeed / 120e6);
      if (s.alive && reduced()) return;
      s.frame(now);
    };
    raf = requestAnimationFrame(loop);
    const move = (e: PointerEvent) => (s.mouse = { x: e.clientX, y: e.clientY });
    addEventListener("pointermove", move, { passive: true });
    window.dispatchEvent(new CustomEvent("velo-stage", { detail: s }));
    return () => {
      cancelAnimationFrame(raf);
      removeEventListener("pointermove", move);
      s.free();
    };
  });

  $effect(() => {
    if (stage) stage.look = look;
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
