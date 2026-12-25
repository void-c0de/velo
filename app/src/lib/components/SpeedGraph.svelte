<script lang="ts">
  // Weicher Speed-Graph auf Canvas. Zeichnet per rAF und gleitet zwischen den Datenpunkten,
  // damit die Kurve flüssig "läuft", obwohl nur 5 Werte/s ankommen.
  // Die Machart (Fläche, Linie, Säulen) steht am nächsten Element mit data-graph.
  import { theme } from "$lib/themes/theme.svelte";

  /** `sample`: kleine Probe in der Auswahl. Ihre Fläche ist kräftiger, sonst sähe sie aus wie die Linie. */
  let { data, height = 64, fill = true, sample = false }: { data: number[]; height?: number; fill?: boolean; sample?: boolean } = $props();

  let canvas: HTMLCanvasElement;
  let w = $state(0);

  interface Plot {
    grad: CanvasGradient;
    y: (v: number) => number;
    cw: number;
    ch: number;
    dpr: number;
  }

  /** Weiche Linie, mit `under` samt Fläche in dieser Farbe */
  function curve(ctx: CanvasRenderingContext2D, pts: number[], { grad, y, cw, ch, dpr, x0, step, under }: Plot & { x0: number; step: number; under: string | null }) {
    ctx.beginPath();
    ctx.moveTo(x0, y(pts[0]));
    for (let i = 1; i < pts.length; i++) {
      const xa = x0 + (i - 1) * step;
      const xb = x0 + i * step;
      const xm = (xa + xb) / 2;
      ctx.bezierCurveTo(xm, y(pts[i - 1]), xm, y(pts[i]), xb, y(pts[i]));
    }
    ctx.strokeStyle = grad;
    ctx.lineWidth = 1.8 * dpr;
    ctx.lineJoin = "round";
    ctx.stroke();
    if (!under) return;
    ctx.lineTo(cw, ch);
    ctx.lineTo(x0, ch);
    ctx.closePath();
    const g2 = ctx.createLinearGradient(0, 0, 0, ch);
    // color-mix() mit 0 % läuft ins Schwarze aus: dunkel gewollt, hell sähe es grau aus
    const light = theme.blocks.tone === "light";
    if (sample) {
      g2.addColorStop(0, `color-mix(in srgb, ${under} 65%, transparent)`);
      g2.addColorStop(1, `color-mix(in srgb, ${under} 30%, transparent)`);
    } else {
      g2.addColorStop(0, light ? `${under}47` : `color-mix(in srgb, ${under} 28%, transparent)`);
      g2.addColorStop(1, light ? `${under}00` : `color-mix(in srgb, ${under} 0%, transparent)`);
    }
    ctx.fillStyle = g2;
    ctx.fill();
  }

  /** Säulen, je eine für mehrere Messwerte, ältere blasser. Von rechts gezählt, damit sie beim Weiterlaufen nicht flimmern. */
  function bars(ctx: CanvasRenderingContext2D, pts: number[], { grad, y, cw, ch, dpr }: Plot) {
    // Klein in der Kopfzeile: weniger, dafür erkennbare Säulen, und blass, weil die Zahl darauf steht
    const small = height < 40;
    const per = small ? 6 : 3;
    const count = 120 / per;
    const width = cw / count;
    ctx.fillStyle = grad;
    for (let k = 0; k < count && k * per < pts.length; k++) {
      const part = pts.slice(Math.max(0, pts.length - per * (k + 1)), pts.length - per * k);
      ctx.globalAlpha = (1 - (0.6 * k) / count) * (small ? 0.42 : 1);
      const top = y(part.reduce((s, v) => s + v, 0) / part.length);
      ctx.fillRect(cw - (k + 1) * width, top, Math.max(1, width - 1.5 * dpr), ch - top);
    }
    ctx.globalAlpha = 1;
  }

  let shownMax = 1;
  $effect(() => {
    void theme.rev; // andere Farben oder Machart: neu zeichnen
    const ctx = canvas.getContext("2d")!;
    let raf = 0;
    let lastKey = "";
    const draw = () => {
      raf = requestAnimationFrame(draw);
      const dpr = devicePixelRatio || 1;
      const cw = Math.max(1, Math.round(w * dpr));
      const ch = Math.round(height * dpr);
      const pts = data.slice(-120);
      const max = Math.max(1, ...pts) * 1.15;
      // Nur zeichnen, wenn sich etwas geändert hat (Leerlauf-CPU ~0)
      const key = `${cw}x${ch}:${data.length}:${pts[pts.length - 1] ?? 0}`;
      const settling = Math.abs(max - shownMax) / max > 0.004;
      if (key === lastKey && !settling) return;
      lastKey = key;
      if (canvas.width !== cw || canvas.height !== ch) {
        canvas.width = cw;
        canvas.height = ch;
      }
      ctx.clearRect(0, 0, cw, ch);
      shownMax += (max - shownMax) * 0.12; // Skala gleitet statt zu springen
      if (pts.length > 1) {
        const step = cw / 119;
        const x0 = cw - (pts.length - 1) * step;
        const y = (v: number) => ch - 2 * dpr - (v / shownMax) * (ch - 6 * dpr);
        const css = getComputedStyle(canvas);
        const [a, b] = ["--accent", "--accent-2"].map((n) => css.getPropertyValue(n).trim());
        const grad = ctx.createLinearGradient(0, 0, cw, 0);
        grad.addColorStop(0, a);
        grad.addColorStop(1, b);
        const kind = canvas.closest<HTMLElement>("[data-graph]")?.dataset.graph;
        if (kind === "bars") bars(ctx, pts, { grad, y, ch, cw, dpr });
        else curve(ctx, pts, { grad, y, ch, cw, dpr, x0, step, under: fill && kind !== "line" ? a : null });
      }
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  });
</script>

<div class="wrap" bind:clientWidth={w} style:height="{height}px">
  <canvas bind:this={canvas} style:width="{w}px" style:height="{height}px"></canvas>
</div>

<style>
  .wrap {
    width: 100%;
    position: relative;
  }
  canvas {
    display: block;
  }
</style>
