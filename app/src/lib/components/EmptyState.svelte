<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { gsap } from "$lib/motion";

  let root: HTMLElement;
  const searching = $derived(!!dl.query.trim());

  $effect(() => {
    const ctx = gsap.context(() => {
      gsap.from(".e-anim", { y: 14, opacity: 0, duration: 0.7, stagger: 0.08, ease: "power3.out" });
      // Pfeil "atmet" sanft
      gsap.to(".arrow", { y: 6, duration: 1.4, repeat: -1, yoyo: true, ease: "sine.inOut" });
      gsap.to(".ring", { scale: 1.15, opacity: 0, duration: 2.4, repeat: -1, ease: "power1.out", stagger: 0.8 });
    }, root);
    return () => ctx.revert();
  });
</script>

<div class="empty" bind:this={root}>
  <div class="art e-anim">
    <div class="ring"></div>
    <div class="ring"></div>
    <svg class="arrow" viewBox="0 0 48 48" aria-hidden="true">
      <defs>
        <linearGradient id="eg" x1="0" y1="0" x2="1" y2="1">
          <stop offset="0" stop-color="var(--accent)" />
          <stop offset="1" stop-color="var(--accent-2)" />
        </linearGradient>
      </defs>
      <path d="M24 8v24M14 23l10 10 10-10M12 40h24" fill="none" stroke="url(#eg)" stroke-width="3.2" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  </div>
  {#if dl.items.length === 0}
    <h2 class="e-anim">{tr("Noch keine Downloads")}</h2>
    <p class="e-anim">{tr("Link oben einfügen,")} <kbd>{tr("Strg")}</kbd> + <kbd>V</kbd> {tr("drücken oder Links ins Fenster ziehen.")}</p>
  {:else}
    <h2 class="e-anim">{tr(searching ? "Keine Treffer" : "Nichts in dieser Ansicht")}</h2>
    {#if searching}<p class="e-anim">{tr("Für „{query}“ gibt es hier nichts.", { query: dl.query.trim() })}</p>{/if}
    <div class="buttons e-anim">
      {#if searching}<button class="btn" onclick={() => (dl.query = "")}>{tr("Suche leeren")}</button>{/if}
      {#if dl.filter !== "all"}
        <button
          class="btn"
          onclick={() => {
            dl.filter = "all";
            dl.query = "";
          }}>{tr("Alle anzeigen")}</button
        >
      {/if}
    </div>
  {/if}
</div>

<style>
  .empty {
    height: 100%;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    padding-bottom: 40px;
    text-align: center;
  }
  .art {
    position: relative;
    width: 96px;
    height: 96px;
    display: grid;
    place-items: center;
    margin-bottom: 14px;
  }
  .ring {
    position: absolute;
    inset: 0;
    border-radius: 50%;
    border: 1.5px solid color-mix(in srgb, var(--accent) 45%, transparent);
  }
  .arrow {
    width: 46px;
    height: 46px;
    filter: drop-shadow(0 6px 18px var(--accent-glow));
  }
  h2 {
    margin: 0;
    font-size: 17px;
    font-weight: 600;
  }
  p {
    margin: 0;
    color: var(--text-dim);
  }
  .buttons {
    display: flex;
    gap: 8px;
    margin-top: 10px;
  }
  .empty p {
    max-width: 100%;
    padding: 0 16px;
    overflow-wrap: anywhere;
  }
  kbd {
    font: inherit;
    font-size: 11.5px;
    padding: 1px 6px;
    border-radius: 5px;
    background: var(--fill-2);
    box-shadow: inset 0 -1px 0 var(--stroke-2), inset 0 0 0 1px var(--stroke);
  }
</style>
