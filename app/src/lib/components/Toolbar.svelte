<script lang="ts">
  import { report } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { menu } from "$lib/focus";
  import { limitText, parseLimit, speed } from "$lib/format";
  import { gsap } from "$lib/motion";
  import Icon from "./Icon.svelte";
  import SpeedGraph from "./SpeedGraph.svelte";

  let { addInput = $bindable(), searchInput = $bindable() }: { addInput?: HTMLInputElement; searchInput?: HTMLInputElement } = $props();

  let url = $state("");
  let busy = $state(false);
  let addBtn: HTMLElement;
  let limitOpen = $state(false);
  let limitEl: HTMLElement;

  const LIMITS = [
    { v: 0, l: "Unbegrenzt" },
    { v: 1 << 20, l: "1 MB/s" },
    { v: 5 << 20, l: "5 MB/s" },
    { v: 10 << 20, l: "10 MB/s" },
    { v: 25 << 20, l: "25 MB/s" },
    { v: 50 << 20, l: "50 MB/s" },
  ];

  const ownLimit = $derived(LIMITS.some((o) => o.v === dl.limit) ? "" : limitText(dl.limit));

  function setOwnLimit(e: SubmitEvent) {
    e.preventDefault();
    const text = new FormData(e.currentTarget as HTMLFormElement).get("limit");
    const bps = parseLimit(String(text ?? ""));
    if (bps === null) {
      dl.toast("error", tr("Gib das Limit als Zahl in MB/s ein, zum Beispiel 2,5."));
      return;
    }
    void dl.setLimit(bps);
    limitOpen = false;
  }

  async function submit(e: SubmitEvent) {
    e.preventDefault();
    if (!url.trim() || busy) return;
    busy = true;
    gsap.fromTo(addBtn, { scale: 0.9 }, { scale: 1, duration: 0.5, ease: "elastic.out(1.2, 0.4)" });
    const sent = url;
    try {
      const plan = e.submitter instanceof HTMLButtonElement && e.submitter.value === "plan";
      const n = await dl.addFromText(sent, undefined, plan);
      // Inzwischen Getipptes nicht löschen
      if (n > 0 && url === sent) url = "";
    } catch (error) {
      dl.toast("error", report(error));
    } finally {
      busy = false;
    }
  }
</script>

<svelte:window
  onpointerdown={(e) => limitOpen && !limitEl.contains(e.target as Node) && (limitOpen = false)}
/>

<header>
  <form class="add" onsubmit={submit}>
    <span class="lead"><Icon name="link" /></span>
    <input
      bind:this={addInput}
      bind:value={url}
      placeholder={tr("Link einfügen, mehrere gehen auch …")}
      spellcheck="false"
      aria-label={tr("Download-Link")}
    />
    <button class="go" bind:this={addBtn} disabled={busy || !url.trim()} aria-label={tr("Hinzufügen")}>
      {#if busy}<span class="spin"></span>{:else}<Icon name="plus" />{/if}
      <span>{tr("Laden")}</span>
    </button>
    <button class="btn plan" type="submit" value="plan" disabled={busy || !url.trim()} aria-label={tr("Download planen")}>{tr("Planen")}</button>
  </form>

  <label class="search">
    <Icon name="search" size={14} />
    <input
      bind:this={searchInput}
      bind:value={dl.query}
      placeholder={tr("Suchen")}
      title={tr("Sucht in Name, Adresse und Ordner (Strg+F, Esc leert die Suche)")}
      spellcheck="false"
      aria-label={tr("Downloads durchsuchen")}
      onkeydown={(e) => {
        if (e.key !== "Escape") return;
        dl.query = "";
        e.currentTarget.blur();
      }}
    />
    {#if dl.query}
      <button
        class="clear"
        type="button"
        title={tr("Suche leeren")}
        aria-label={tr("Suche leeren")}
        onclick={() => {
          dl.query = "";
          searchInput?.focus();
        }}><Icon name="close" size={12} /></button
      >
    {/if}
  </label>

  <div class="meter">
    <div class="graph"><SpeedGraph data={dl.totalHistory} height={30} /></div>
    <div class="speed num">{speed(dl.totalSpeed)}</div>
  </div>

  <div class="limit" bind:this={limitEl}>
    <button class="icon-btn" class:on={dl.limit > 0} aria-haspopup="menu" aria-expanded={limitOpen} onclick={() => (limitOpen = !limitOpen)} aria-label={tr("Speed-Limit")} title={dl.limit ? tr("Speed-Limit: {limit}", { limit: speed(dl.limit) }) : tr("Speed-Limit")}>
      <Icon name="gauge" />
    </button>
    {#if limitOpen}
      <div class="menu" role="menu" aria-label={tr("Speed-Limit")} use:menu={() => (limitOpen = false)}>
        {#each LIMITS as o}
          <button
            role="menuitemradio"
            aria-checked={dl.limit === o.v}
            class:sel={dl.limit === o.v}
            onclick={() => {
              dl.setLimit(o.v);
              limitOpen = false;
            }}>{tr(o.l)}</button
          >
        {/each}
        <form class="own" class:sel={!!ownLimit} onsubmit={setOwnLimit}>
          <input name="limit" inputmode="decimal" autocomplete="off" value={ownLimit} placeholder={tr("Eigenes")} aria-label={tr("Eigenes Limit in MB/s")} />
          <span>MB/s</span>
          <button class="icon-btn" tabindex="-1" title={tr("Limit übernehmen")} aria-label={tr("Limit übernehmen")}><Icon name="check" /></button>
        </form>
      </div>
    {/if}
  </div>
  <button class="icon-btn" onclick={() => (dl.settingsOpen = true)} aria-label={tr("Einstellungen")} title={tr("Einstellungen (Strg+,)")}>
    <Icon name="gear" />
  </button>
</header>

<style>
  header {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 4px 16px 12px 6px;
  }
  .add {
    flex: 1;
    min-width: 240px;
    display: flex;
    align-items: center;
    height: 40px;
    border-radius: 11px;
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke);
    transition: box-shadow 200ms var(--ease), background 200ms var(--ease);
  }
  .add:focus-within {
    background: var(--fill-3);
    box-shadow: inset 0 0 0 1px var(--accent), 0 0 0 4px var(--accent-soft);
  }
  .lead {
    padding: 0 6px 0 13px;
    color: var(--text-faint);
    display: grid;
  }
  .add input {
    flex: 1;
    min-width: 0;
    height: 100%;
    border: 0;
    outline: 0;
    background: none;
    user-select: text;
    text-overflow: ellipsis;
  }
  .add input::placeholder,
  .search input::placeholder {
    color: var(--text-faint);
  }
  .plan {
    height: 30px;
    margin-right: 5px;
  }
  .go {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    height: 30px;
    margin-right: 5px;
    padding: 0 14px 0 10px;
    border-radius: 8px;
    font-weight: 600;
    color: var(--on-accent);
    background: linear-gradient(120deg, var(--accent), var(--accent-2));
    box-shadow: 0 4px 16px var(--accent-glow);
    transition: filter 150ms var(--ease), opacity 150ms var(--ease);
  }
  .go:hover {
    filter: brightness(1.1);
  }
  .go:disabled {
    opacity: 0.45;
    box-shadow: none;
  }
  .spin {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    border: 2px solid color-mix(in srgb, currentColor 25%, transparent);
    border-top-color: var(--on-accent);
    animation: spin 700ms linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .search {
    display: flex;
    align-items: center;
    gap: 7px;
    height: 34px;
    width: 180px;
    padding: 0 10px;
    border-radius: 9px;
    color: var(--text-faint);
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
  .search:focus-within {
    box-shadow: inset 0 0 0 1px var(--stroke-2);
  }
  .search input {
    flex: 1;
    min-width: 0;
    border: 0;
    outline: 0;
    background: none;
    color: var(--text);
    user-select: text;
  }
  .clear {
    flex: none;
    display: grid;
    place-items: center;
    width: 20px;
    height: 20px;
    margin-right: -4px;
    border-radius: 6px;
  }
  .clear:hover {
    color: var(--text);
    background: var(--fill-3);
  }
  .meter {
    width: 150px;
    position: relative;
    height: 34px;
    border-radius: 9px;
    overflow: hidden;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
  .graph {
    position: absolute;
    inset: 2px 0 0;
    opacity: 0.85;
  }
  .speed {
    position: absolute;
    right: 9px;
    top: 50%;
    transform: translateY(-50%);
    font-weight: 600;
    font-size: 12.5px;
    text-shadow: 0 1px 6px var(--halo);
  }
  .limit {
    position: relative;
  }
  @container main (max-width: 760px) {
    .search {
      width: 130px;
    }
    .meter {
      width: 110px;
    }
  }
  /* Schmal: die Link-Zeile bekommt eine eigene Reihe */
  @container main (max-width: 680px) {
    header {
      flex-wrap: wrap;
    }
    .add {
      flex-basis: 100%;
    }
    .search {
      flex: 1;
      min-width: 120px;
    }
  }
  /* Kleinstes Fenster neben der Leiste „Aussehen“: das Zahnrad bleibt in der Reihe */
  @container main (max-width: 400px) {
    .search {
      min-width: 60px;
    }
  }
  .icon-btn.on {
    color: var(--warn);
  }
  .menu {
    top: 36px;
  }
  .own {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: 4px;
    padding: 4px 4px 2px 5px;
    color: var(--text-dim);
    border-top: 1px solid var(--stroke);
  }
  .own.sel {
    color: var(--accent);
  }
  .own input {
    width: 68px;
    height: 26px;
    padding: 0 7px;
    border: 0;
    border-radius: 6px;
    outline: 0;
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
    user-select: text;
  }
  .own input:focus {
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .menu .own button {
    width: 26px;
    height: 26px;
    margin-left: auto;
    padding: 0;
  }
</style>
