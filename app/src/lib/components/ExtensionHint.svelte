<script lang="ts">
  // Einmaliger Hinweis für neue Nutzer. Wer ihn schließt oder einrichtet, sieht ihn nie wieder.
  import { tick } from "svelte";
  import { slide } from "svelte/transition";
  import { dl } from "$lib/downloads.svelte";
  import { extension } from "$lib/extension.svelte";
  import { tr } from "$lib/i18n.svelte";
  import Icon from "./Icon.svelte";

  const anim = { duration: matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 180 };

  async function setup() {
    extension.dismiss();
    dl.settingsOpen = true;
    await tick();
    document.getElementById("extension-settings")?.scrollIntoView({ block: "start" });
  }
</script>

{#if extension.hint}
  <section class="hint" aria-label={tr("Browser-Erweiterung")} transition:slide={anim}>
    <Icon name="link" />
    <p><b>{tr("Downloads direkt aus dem Browser")}</b> {tr("Mit der Erweiterung übernimmt Velo Downloads aus deinem Browser.")}</p>
    <button class="btn" onclick={setup}>{tr("Einrichten")}</button>
    <button class="icon-btn" title={tr("Nicht mehr zeigen")} aria-label={tr("Nicht mehr zeigen")} onclick={() => extension.dismiss()}><Icon name="close" /></button>
  </section>
{/if}

<style>
  .hint {
    display: flex;
    align-items: center;
    gap: 10px;
    flex-shrink: 0;
    margin: 0 16px 10px 6px;
    padding: 8px 8px 8px 12px;
    border-radius: 12px;
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
    font-size: 12.5px;
  }
  p {
    flex: 1;
    min-width: 0;
    margin: 0;
    color: var(--text-dim);
  }
  b {
    font-weight: 600;
    color: var(--text);
  }
</style>
