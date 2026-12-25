<script lang="ts">
  // Über der Liste: Archive, die Velo anbietet, entpackt oder nicht entpacken konnte.
  import { byUrgency, jobText, underway } from "$lib/archive";
  import { explain } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import { slide } from "svelte/transition";
  import { dl } from "$lib/downloads.svelte";
  import Icon from "./Icon.svelte";

  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const anim = { duration: reduced ? 0 : 180 };

  const FEW = 4;
  let all = $state(false);
  const shown = $derived(byUrgency(dl.archiveJobs).slice(0, all ? undefined : FEW));
  const offers = $derived(dl.archiveJobs.filter((j) => j.status === "offered").length);
  const idle = $derived(dl.archiveJobs.filter((j) => !underway(j)).length);
</script>

{#if dl.archiveJobs.length}
  <section class="jobs" aria-label={tr("Archive")} transition:slide={anim}>
    <header>
      <span class="title">{tr("Archive")} · {dl.archiveJobs.length}</span>
      {#if offers > 1}<button class="mini" onclick={() => dl.startArchives(null)}>{tr("Alle entpacken")}</button>{/if}
      {#if idle > 1}<button class="mini" onclick={() => dl.dismissArchives(null)}>{tr("Alle ausblenden")}</button>{/if}
    </header>
    <div class="list">
      {#each shown as j (j.key)}
        {@const stopping = dl.stopping.includes(j.key)}
        {@const status = jobText(j, stopping)}
        <div class="job {j.status}" role="group" aria-label={j.name} transition:slide={anim}>
          <span class="dot"></span>
          <span class="name" title={j.name}>{j.name}</span>
          <span class="status" aria-live="polite" title={j.error ? explain(j.error) : status}>{status}</span>
          {#if j.status === "running"}
            <span class="num">{j.percent} %</span>
            <div class="bar" role="progressbar" aria-label={status} aria-valuemin="0" aria-valuemax="100" aria-valuenow={j.percent}>
              <span class="fill" style:transform="scaleX({j.percent / 100})"></span>
            </div>
            <button class="mini" disabled={stopping} onclick={() => dl.dismissArchives([j.key])}>{tr("Abbrechen")}</button>
          {:else if j.status === "offered"}
            <button class="mini" onclick={() => dl.startArchives([j.key])}>{tr("Entpacken")}</button>
          {:else if j.status === "password"}
            <button class="mini" onclick={() => dl.openArchiveJob(j)}>{tr("Eingeben")}</button>
          {:else if j.status === "problem"}
            <button class="mini" onclick={() => dl.openArchiveJob(j)}>{tr("Ansehen")}</button>
            {#if j.error}<button class="mini" onclick={() => dl.startArchives([j.key])}>{tr("Erneut")}</button>{/if}
          {:else if j.status === "done"}
            <button class="mini" onclick={() => dl.openFolder(j.folder)}>{tr("Ordner öffnen")}</button>
          {/if}
          {#if j.status !== "running" && j.status !== "cleaning"}
            {@const label = j.status === "waiting" ? tr("{name} nicht entpacken", { name: j.name }) : tr("{name} ausblenden", { name: j.name })}
            <button class="x" aria-label={label} title={label} onclick={() => dl.dismissArchives([j.key])}><Icon name="close" size={12} /></button>
          {/if}
        </div>
      {/each}
    </div>
    {#if dl.archiveJobs.length > FEW}
      <button class="more" aria-expanded={all} onclick={() => (all = !all)}>
        {all ? tr("Weniger anzeigen") : tr("und {n} weitere", { n: dl.archiveJobs.length - shown.length })}
      </button>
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
  /* Aufgeklappt bleibt Platz für die Downloads darunter */
  .list {
    max-height: 34vh;
    overflow-y: auto;
  }
  .title {
    flex: 1;
    min-width: 0;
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
  button:hover:not(:disabled) {
    color: var(--text);
  }
  button:disabled {
    opacity: 0.5;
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
  .password .dot,
  .running .dot {
    background: var(--accent);
  }
  .problem .dot {
    background: var(--warn);
  }
  .done .dot {
    background: var(--ok);
  }
  /* Name und Stand geben nach, die Knöpfe nie */
  .name,
  .status {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .name {
    flex: 1 1 0;
    min-width: 60px;
  }
  .status {
    flex: 0 1 auto;
    min-width: 0;
    max-width: 60%;
  }
  .status,
  .num {
    color: var(--text-dim);
  }
  .more {
    padding: 3px 0;
    background: none;
  }
  .password .status {
    color: var(--accent);
  }
  .problem .status {
    color: var(--warn);
  }
  .num {
    flex: none;
    min-width: 38px;
    text-align: right;
  }
  .bar {
    flex: 0 1 90px;
    min-width: 24px;
    height: 5px;
    overflow: hidden;
    border-radius: 5px;
    background: var(--fill-3);
  }
  .bar span {
    display: block;
    height: 100%;
    background: var(--flow);
    transform-origin: left;
    transition: transform 200ms var(--ease);
  }
  @media (prefers-reduced-motion: reduce) {
    .bar span {
      transition: none;
    }
  }
</style>
