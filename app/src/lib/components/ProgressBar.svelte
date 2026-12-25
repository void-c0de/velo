<script lang="ts">
  // Fortschrittsbalken einer Zeile. Das Aussehen tauscht der Baustein „bar“.
  import type { DlState } from "$lib/types";

  /** `pct`: 0 bis 100 */
  let { pct, state }: { pct: number; state: DlState } = $props();
</script>

<div class="bar {state}" aria-hidden="true">
  <div class="fill" style:transform="scaleX({pct / 100})"></div>
</div>

<style>
  .bar {
    position: relative;
    height: 4px;
    border-radius: 4px;
    background: var(--fill-2);
    overflow: hidden;
  }
  .fill {
    position: absolute;
    inset: 0;
    transform-origin: left;
    border-radius: 4px;
    background: var(--flow);
    /* glättet die Sprünge zwischen den 30-Hz-Updates */
    transition: transform 200ms linear;
    will-change: transform;
  }
  .running .fill::after {
    content: "";
    position: absolute;
    inset: 0;
    background: linear-gradient(90deg, transparent, color-mix(in srgb, var(--glint) 45%, transparent), transparent);
    background-size: 40% 100%;
    background-repeat: no-repeat;
    animation: sweep 1.6s var(--ease) infinite;
  }
  @keyframes sweep {
    from {
      background-position: -60% 0;
    }
    to {
      background-position: 160% 0;
    }
  }
  .done .fill {
    background: linear-gradient(90deg, var(--ok), var(--ok-2));
    opacity: 0.55;
  }
  .paused .fill,
  .queued .fill {
    background: var(--text-faint);
  }
  .failed .fill {
    background: var(--bad);
  }
</style>
