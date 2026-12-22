<script lang="ts">
  // Weicher Speed-Graph auf Canvas. Zeichnet per rAF und gleitet zwischen den Datenpunkten,
  // damit die Kurve flüssig "läuft", obwohl nur 5 Werte/s ankommen.
  let { data, height = 64, fill = true }: { data: number[]; height?: number; fill?: boolean } = $props();

  let canvas: HTMLCanvasElement;
  let w = $state(0);

  $effect(() => {
    const ctx = canvas.getContext("2d")!;
    let raf = 0;
    let shownMax = 1;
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
        ctx.beginPath();
        ctx.moveTo(x0, y(pts[0]));
        for (let i = 1; i < pts.length; i++) {
          const xa = x0 + (i - 1) * step;
          const xb = x0 + i * step;
          const xm = (xa + xb) / 2;
          ctx.bezierCurveTo(xm, y(pts[i - 1]), xm, y(pts[i]), xb, y(pts[i]));
        }
        const css = getComputedStyle(canvas);
        const [a, b] = ["--accent", "--accent-2"].map((n) => css.getPropertyValue(n).trim());
        const grad = ctx.createLinearGradient(0, 0, cw, 0);
        grad.addColorStop(0, a);
        grad.addColorStop(1, b);
        ctx.strokeStyle = grad;
        ctx.lineWidth = 1.8 * dpr;
        ctx.lineJoin = "round";
        ctx.stroke();
        if (fill) {
          ctx.lineTo(cw, ch);
          ctx.lineTo(x0, ch);
          ctx.closePath();
          const g2 = ctx.createLinearGradient(0, 0, 0, ch);
          g2.addColorStop(0, `color-mix(in srgb, ${a} 28%, transparent)`);
          g2.addColorStop(1, `color-mix(in srgb, ${a} 0%, transparent)`);
          ctx.fillStyle = g2;
          ctx.fill();
        }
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
