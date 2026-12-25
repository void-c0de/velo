<script lang="ts">
  import { report } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { slide } from "svelte/transition";
  import { dl } from "$lib/downloads.svelte";
  import type { BrowserJob } from "$lib/types";
  import Icon from "./Icon.svelte";

  const TEXT: Record<BrowserJob["status"], string> = {
    waiting: "wartet",
    open: "öffnet im Browser …",
    working: "Erweiterung startet den Download …",
    captcha: "Captcha im Browser lösen",
    manual: "Bitte im Browser selbst auf Download klicken",
    paused: "wartet seit dem letzten Start",
  };
  const status = (j: BrowserJob) =>
    j.page_first ? tr("wartet auf die offene Seite") : j.no_slot ? tr("wartet auf einen freien Download-Platz") : tr(TEXT[j.status]);
  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const anim = { duration: reduced ? 0 : 180 };

  // Was den Nutzer braucht, steht oben
  const rank = (j: BrowserJob) => ({ captcha: 0, manual: 1, paused: 2, working: 3, open: 4, waiting: 5 })[j.status];
  const shown = $derived([...dl.browserJobs].sort((a, b) => rank(a) - rank(b)).slice(0, 4));

  const paused = $derived(dl.browserJobs.filter((j) => j.status === "paused").length);

  async function call(cmd: string, id: string | null) {
    try {
      await invoke(cmd, { id });
    } catch (e) {
      dl.toast("error", report(e));
    }
  }
</script>

{#if dl.browserJobs.length}
  <section class="jobs" aria-label={tr("Downloads über den Browser")} transition:slide={anim}>
    <header>
      <span class="title">{tr("Über den Browser")} · {dl.browserJobs.length}</span>
      {#if paused > 1}
        <button class="mini" title={tr("Velo öffnet die Seiten wieder im Browser.")} onclick={() => call("retry_browser_job", null)}>{tr("Alle fortsetzen")}</button>
      {/if}
      <button class="mini" onclick={() => call("cancel_browser_job", null)}>{tr("Alle abbrechen")}</button>
    </header>
    {#each shown as j (j.id)}
      <div class="job" class:needs={["captcha", "manual", "paused"].includes(j.status)} transition:slide={anim}>
        <span class="dot"></span>
        <span class="name" title={j.name}>{j.name}</span>
        <span class="host">{j.host}</span>
        <span class="status" aria-live="polite">{status(j)}</span>
        {#if j.status === "manual"}
          <button class="mini" onclick={() => call("retry_browser_job", j.id)}>{tr("Erneut öffnen")}</button>
        {:else if j.status === "paused"}
          <button class="mini" aria-label={tr("{name} fortsetzen", { name: j.name })} title={tr("Velo öffnet die Seite wieder im Browser.")} onclick={() => call("retry_browser_job", j.id)}>{tr("Fortsetzen")}</button>
        {/if}
        <button class="x" aria-label={tr("Abbrechen")} onclick={() => call("cancel_browser_job", j.id)}><Icon name="close" size={12} /></button>
      </div>
    {/each}
    {#if dl.browserJobs.length > shown.length}
      <div class="more">{tr("und {n} weitere", { n: dl.browserJobs.length - shown.length })}</div>
    {/if}
  </section>
{/if}

<style>
  .jobs {
    margin: 0 16px 10px 6px;
    padding: 8px 12px;
    border-radius: 12px;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    font-size: 12.5px;
  }
  header,
  .job {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 28px;
  }
  .title {
    flex: 1;
    font-weight: 600;
  }
  button {
    flex: none;
    white-space: nowrap;
    padding: 3px 9px;
    border-radius: 7px;
    color: var(--text-dim);
    background: var(--fill-2);
  }
  button:hover {
    color: var(--text);
  }
  .x {
    padding: 5px;
    background: none;
  }
  .dot {
    width: 7px;
    height: 7px;
    flex: none;
    border-radius: 50%;
    background: var(--text-faint);
  }
  .needs .dot {
    background: var(--accent);
  }
  .needs .status {
    color: var(--accent);
  }
  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .host {
    flex: 1;
    min-width: 60px;
    overflow: hidden;
    text-overflow: ellipsis;
    color: var(--text-faint);
    white-space: nowrap;
  }
  .status {
    flex: none;
  }
  .status,
  .more {
    color: var(--text-dim);
  }
</style>
