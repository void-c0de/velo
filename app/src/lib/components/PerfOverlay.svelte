<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Leistungsanzeige (Strg+Umschalt+F): Bilder/s, Live-Updates/s, Zeilen im DOM, JS-Speicher.
  import { dl } from "$lib/downloads.svelte";

  let on = $state(false);
  let fps = $state(0);
  let worst = $state(0);
  let tps = $state(0);
  let rows = $state(0);
  let heap = $state(0);

  $effect(() => {
    if (!on) return;
    let raf = 0;
    let frames = 0;
    let maxGap = 0;
    let last = performance.now();
    let t0 = last;
    let ticks0 = dl.tickCount;
    const loop = (now: number) => {
      frames++;
      maxGap = Math.max(maxGap, now - last);
      last = now;
      if (now - t0 >= 1000) {
        const s = (now - t0) / 1000;
        fps = Math.round(frames / s);
        worst = Math.round(maxGap);
        tps = Math.round((dl.tickCount - ticks0) / s);
        rows = document.querySelectorAll(".row").length;
        const m = (performance as unknown as { memory?: { usedJSHeapSize: number } }).memory;
        heap = m ? Math.round(m.usedJSHeapSize / 1048576) : 0;
        frames = 0;
        maxGap = 0;
        t0 = now;
        ticks0 = dl.tickCount;
      }
      raf = requestAnimationFrame(loop);
    };
    raf = requestAnimationFrame(loop);
    return () => cancelAnimationFrame(raf);
  });
</script>

<svelte:window
  onkeydown={(e) => {
    if (e.ctrlKey && e.shiftKey && e.key.toLowerCase() === "f") {
      e.preventDefault();
      on = !on;
    }
  }}
/>

{#if on}
  <div class="perf num" aria-hidden="true">
    <div><b class:bad={fps < 50}>{fps}</b> FPS</div>
    <div><b class:bad={worst > 34}>{worst}</b> {tr("ms max. Frame")}</div>
    <div><b>{tps}</b> {tr("Updates/s")}</div>
    <div><b>{rows}</b> {tr("Zeilen im DOM")}</div>
    {#if heap}<div><b>{heap}</b> MB JS</div>{/if}
  </div>
{/if}

<style>
  .perf {
    position: fixed;
    left: 12px;
    bottom: 12px;
    z-index: 70;
    padding: 8px 12px;
    border-radius: 10px;
    font-size: 11.5px;
    line-height: 1.6;
    color: var(--text-dim);
    background: rgba(10, 12, 20, 0.88);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
    pointer-events: none;
  }
  b {
    color: var(--ok);
    display: inline-block;
    min-width: 30px;
    text-align: right;
    margin-right: 4px;
  }
  b.bad {
    color: var(--bad);
  }
</style>
