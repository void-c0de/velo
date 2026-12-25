<script lang="ts">
  // Segment-Visualizer: die ganze Datei als Band. Jede Verbindung ist eine Spur in eigener
  // Farbe; aktive Spuren tragen einen leuchtenden Kopf, der sich vorwärts schiebt.
  // Verlauf und Leuchten gibt es nur bei glänzenden Balken, sonst volle Farben (Baustein „bar“).
  import { theme } from "$lib/themes/theme.svelte";
  import type { SegView } from "$lib/types";

  let { segments, total, done }: { segments: SegView[]; total: number | null; done: boolean } = $props();

  let canvas: HTMLCanvasElement;
  let w = $state(0);
  const H = 34;

  $effect(() => {
    void theme.rev; // andere Farben: neu zeichnen
    const ctx = canvas.getContext("2d")!;
    let raf = 0;
    // Anzeige-Stand pro Segment, gleitet zum echten Stand (60 fps trotz 5 Updates/s)
    const shown = new Map<number, number>();
    let t0 = performance.now();
    let lastKey = "";
    let moving = true;
    const look = canvas.closest<HTMLElement>("[data-bar]")?.dataset.bar ?? "velo";
    const shiny = look === "velo" || look === "glass" || look === "gloss";
    const draw = (now: number) => {
      raf = requestAnimationFrame(draw);
      const dt = Math.min(0.1, (now - t0) / 1000);
      t0 = now;
      const dpr = devicePixelRatio || 1;
      const cw = Math.max(1, Math.round(w * dpr));
      const ch = Math.round(H * dpr);
      // Nur zeichnen, solange sich etwas bewegt (Leerlauf-CPU ~0)
      const key = `${cw}x${ch}:${done}:${total}:${segments.map((s) => `${s.start}-${s.end}-${s.committed}`).join()}`;
      moving ||= segments.some((s) => s.active);
      if (key === lastKey && !moving) return;
      lastKey = key;
      moving = false;
      const css = getComputedStyle(canvas);
      const colors = css.getPropertyValue("--lanes").split(",").map((c) => c.trim());
      if (canvas.width !== cw || canvas.height !== ch) {
        canvas.width = cw;
        canvas.height = ch;
      }
      ctx.clearRect(0, 0, cw, ch);
      const r = (parseFloat(css.borderTopLeftRadius) || 0) * dpr;
      ctx.save();
      roundRect(ctx, 0, 0, cw, ch, r);
      ctx.clip();
      ctx.fillStyle = css.getPropertyValue("--track");
      ctx.fillRect(0, 0, cw, ch);

      if (done || !total) {
        const faded = (name: string) => `color-mix(in srgb, ${css.getPropertyValue(name)} 55%, transparent)`;
        const g = ctx.createLinearGradient(0, 0, cw, 0);
        g.addColorStop(0, done ? faded("--ok") : css.getPropertyValue("--control-hover"));
        g.addColorStop(1, done ? faded("--ok-2") : css.getPropertyValue("--control-hover"));
        ctx.fillStyle = g;
        ctx.fillRect(0, 0, cw, ch);
      } else {
        const sorted = [...segments].sort((a, b) => a.start - b.start);
        const x = (v: number) => (v / total) * cw;
        sorted.forEach((s, i) => {
          const c = colors[i % colors.length];
          const target = s.committed;
          const cur = shown.get(s.start) ?? s.start;
          let next = cur + (target - cur) * Math.min(1, dt * 8);
          if (Math.abs(target - next) < total / cw / 4) next = target;
          else moving = true;
          shown.set(s.start, next);
          const x0 = x(s.start);
          const x1 = x(Math.min(next, s.end));
          const xe = x(s.end);
          // Rest des Segments als feine Spur
          ctx.fillStyle = hexA(c, shiny ? 0.1 : 0.16);
          ctx.fillRect(x0, 0, xe - x0, ch);
          // geladener Teil
          const g = ctx.createLinearGradient(x0, 0, Math.max(x0 + 1, x1), 0);
          g.addColorStop(0, hexA(c, shiny ? 0.35 : s.active ? 0.9 : 0.55));
          g.addColorStop(1, hexA(c, shiny ? (s.active ? 0.95 : 0.6) : s.active ? 0.9 : 0.55));
          ctx.fillStyle = g;
          ctx.fillRect(x0, 0, x1 - x0, ch);
          // leuchtender Kopf bei aktiven Verbindungen
          if (s.active && next < s.end && shiny) {
            const pulse = 0.65 + 0.35 * Math.sin(now / 180 + i);
            const glow = ctx.createRadialGradient(x1, ch / 2, 0, x1, ch / 2, 14 * dpr);
            glow.addColorStop(0, hexA("#ffffff", 0.85 * pulse));
            glow.addColorStop(0.3, hexA(c, 0.6 * pulse));
            glow.addColorStop(1, hexA(c, 0));
            ctx.fillStyle = glow;
            ctx.fillRect(x1 - 14 * dpr, 0, 28 * dpr, ch);
            ctx.fillStyle = "#fff";
            ctx.fillRect(x1 - dpr, 3 * dpr, 2 * dpr, ch - 6 * dpr);
          }
          // Trennlinie zwischen Segmenten, ohne Glanz eine echte Lücke
          if (shiny) {
            ctx.fillStyle = "rgba(0,0,0,0.35)";
            ctx.fillRect(x0, 0, Math.max(1, dpr), ch);
          } else if (i) ctx.clearRect(x0, 0, 2 * dpr, ch);
        });
      }
      ctx.restore();
    };
    raf = requestAnimationFrame(draw);
    return () => cancelAnimationFrame(raf);
  });

  function roundRect(c: CanvasRenderingContext2D, x: number, y: number, w: number, h: number, r: number) {
    c.beginPath();
    c.moveTo(x + r, y);
    c.arcTo(x + w, y, x + w, y + h, r);
    c.arcTo(x + w, y + h, x, y + h, r);
    c.arcTo(x, y + h, x, y, r);
    c.arcTo(x, y, x + w, y, r);
    c.closePath();
  }

  function hexA(hex: string, a: number) {
    const n = parseInt(hex.slice(1), 16);
    return `rgba(${(n >> 16) & 255},${(n >> 8) & 255},${n & 255},${a})`;
  }
</script>

<div class="wrap" bind:clientWidth={w}>
  <canvas bind:this={canvas} style:width="{w}px" style:height="{H}px"></canvas>
</div>

<style>
  .wrap {
    width: 100%;
  }
  canvas {
    display: block;
    /* ab Werk 6px. Eckig ist --radius 0 ohne Einheit: Das macht die Zeile ungültig, also auch keine Rundung */
    border-radius: min(var(--radius) * 0.6, 9px);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
</style>
