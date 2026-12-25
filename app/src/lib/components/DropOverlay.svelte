<script lang="ts">
  import { report } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  // Links, Text oder Textdateien ins Fenster ziehen. Das Overlay pulsiert, beim Loslassen "saugt" es die Links ein.
  import { dl } from "$lib/downloads.svelte";
  import { dragKind, readTextFiles } from "$lib/drop";
  import { gsap } from "$lib/motion";
  import { tick } from "svelte";

  let visible = $state(false);
  let kind = $state<"links" | "files">("links");
  let overlay = $state<HTMLElement>();
  let card = $state<HTMLElement>();
  let depth = 0;
  let pulse: gsap.core.Tween | null = null;

  function show() {
    visible = true;
    tick().then(() => {
      if (!overlay || !card) return;
      gsap.fromTo(overlay, { opacity: 0 }, { opacity: 1, duration: 0.2 });
      gsap.fromTo(card, { scale: 0.92, y: 10 }, { scale: 1, y: 0, duration: 0.45, ease: "back.out(2)" });
      // „#rrggbb“ + Deckkraft, gsap kann mit color-mix() nicht rechnen
      const accent = getComputedStyle(card).getPropertyValue("--accent").trim();
      pulse = gsap.fromTo(card, { boxShadow: `0 0 0 0px ${accent}59, inset 0 0 0 2px ${accent}80` }, { boxShadow: `0 0 0 10px ${accent}00, inset 0 0 0 2px ${accent}e6`, repeat: -1, yoyo: true, duration: 0.8 });
    });
  }

  function hide(absorbed = false) {
    pulse?.kill();
    if (!overlay || !card) {
      visible = false;
      return;
    }
    const tl = gsap.timeline({ onComplete: () => (visible = false) });
    if (absorbed) tl.to(card, { scale: 0.6, y: -120, opacity: 0, duration: 0.45, ease: "power3.in" });
    tl.to(overlay, { opacity: 0, duration: 0.2 }, absorbed ? "-=0.15" : 0);
  }

  async function addFiles(files: File[]) {
    const text = await readTextFiles(files);
    if (text === null) dl.toast("info", tr("Velo liest nur Textdateien (.txt) mit Links"));
    else await dl.addFromText(text);
  }

  const kindOf = (e: DragEvent) => dragKind([...(e.dataTransfer?.types ?? [])]);

  $effect(() => {
    // Immer abfangen, sonst öffnet das Fenster eine hineingezogene Datei
    const enter = (e: DragEvent) => {
      e.preventDefault();
      const what = kindOf(e);
      if (!what) return;
      kind = what;
      if (depth++ === 0) show();
    };
    const over = (e: DragEvent) => {
      e.preventDefault();
      if (!kindOf(e) && e.dataTransfer) e.dataTransfer.dropEffect = "none";
    };
    const leave = (e: DragEvent) => {
      if (!kindOf(e) || depth === 0) return;
      if (--depth === 0) hide();
    };
    const drop = (e: DragEvent) => {
      e.preventDefault();
      depth = 0;
      const what = kindOf(e);
      if (!what) return;
      const dt = e.dataTransfer!;
      // Gleich auslesen: nach dem Ereignis sind die Daten weg
      const text = [dt.getData("text/uri-list"), dt.getData("text/plain")].join("\n");
      const html = dt.getData("text/html");
      const files = [...dt.files];
      hide(true);
      (what === "files" ? addFiles(files) : dl.addFromText(text, html)).catch((err) =>
        dl.toast("error", report(err instanceof Error ? err.message : err)),
      );
    };
    window.addEventListener("dragenter", enter);
    window.addEventListener("dragover", over);
    window.addEventListener("dragleave", leave);
    window.addEventListener("drop", drop);
    return () => {
      window.removeEventListener("dragenter", enter);
      window.removeEventListener("dragover", over);
      window.removeEventListener("dragleave", leave);
      window.removeEventListener("drop", drop);
    };
  });
</script>

{#if visible}
  <div class="overlay" bind:this={overlay}>
    <div class="card" bind:this={card}>
      <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M12 4v12M6.5 11L12 16.5 17.5 11M5 20h14" /></svg>
      <div>{tr("Loslassen zum Laden")}</div>
      <small>{tr(kind === "files" ? "Velo liest die Links aus Textdateien (.txt)" : "Alle Links im gezogenen Text werden erkannt")}</small>
    </div>
  </div>
{/if}

<style>
  .overlay {
    position: fixed;
    inset: 0;
    z-index: 50;
    display: grid;
    place-items: center;
    background: rgba(10, 12, 24, 0.55);
    pointer-events: none;
  }
  .card {
    width: 340px;
    padding: 28px;
    border-radius: 20px;
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    font-size: 16px;
    font-weight: 600;
    background: var(--drop);
    box-shadow: 0 0 0 0 color-mix(in srgb, var(--accent) 35%, transparent), inset 0 0 0 2px color-mix(in srgb, var(--accent) 50%, transparent);
  }
  .card svg {
    width: 40px;
    height: 40px;
    fill: none;
    stroke: var(--accent);
    stroke-width: 2;
    stroke-linecap: round;
    stroke-linejoin: round;
  }
  small {
    font-weight: 400;
    font-size: 12.5px;
    color: var(--text-dim);
  }
</style>
