<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Sortierung der Liste. Dieselbe nochmal wählen dreht die Richtung.
  import { dl } from "$lib/downloads.svelte";
  import { menu } from "$lib/focus";
  import { SORTS } from "$lib/listview";
  import Icon from "./Icon.svelte";

  let open = $state(false);
  let root: HTMLElement;
  const label = $derived(tr(SORTS.find((s) => s.key === dl.sort.key)!.label));
</script>

<svelte:window onpointerdown={(e) => open && !root.contains(e.target as Node) && (open = false)} />

<div class="sort" bind:this={root}>
  <button
    class="toggle"
    aria-haspopup="menu"
    aria-expanded={open}
    aria-label={tr(dl.sort.reverse ? "Sortierung: {label}, umgedreht" : "Sortierung: {label}", { label })}
    title={tr("Liste sortieren. Die Startreihenfolge ändert sich dadurch nicht.")}
    onclick={() => (open = !open)}
  >
    <span class="icon" class:reverse={dl.sort.reverse}><Icon name="sort" size={14} /></span><span class="label">{label}</span>
  </button>
  {#if open}
    <div class="menu" role="menu" aria-label={tr("Sortieren nach")} use:menu={() => (open = false)}>
      {#each SORTS as s (s.key)}
        {@const on = dl.sort.key === s.key}
        <button
          role="menuitemradio"
          aria-checked={on}
          class:sel={on}
          title={on && s.key !== "queue" ? tr("Nochmal wählen dreht die Reihenfolge") : undefined}
          onclick={() => {
            dl.sortBy(s.key);
            open = false;
          }}>{tr(s.label)}{#if on && s.key !== "queue"}<span class="turn" aria-hidden="true">{dl.sort.reverse ? "↑" : "↓"}</span>{/if}</button
        >
      {/each}
      <hr />
      <button
        class="group"
        role="menuitemcheckbox"
        aria-checked={dl.grouping}
        title={tr("Zeigt alle Teile eines Archivs als eine Zeile, die sich aufklappen lässt")}
        onclick={() => {
          dl.toggleGrouping();
          open = false;
        }}>{tr("Archive zusammenfassen")}<span class="tick" class:off={!dl.grouping}><Icon name="check" size={14} /></span></button
      >
    </div>
  {/if}
</div>

<style>
  .sort {
    position: relative;
  }
  .toggle {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 10px;
    border-radius: 8px;
    font-size: 12.5px;
    white-space: nowrap;
    color: var(--text-dim);
    transition: background 150ms var(--ease), color 150ms var(--ease);
  }
  .toggle:hover,
  .toggle[aria-expanded="true"] {
    color: var(--text);
    background: var(--fill-3);
  }
  .icon {
    display: grid;
  }
  .icon.reverse {
    transform: scaleY(-1);
  }
  .menu {
    top: 32px;
  }
  .turn {
    float: right;
  }
  .group {
    display: flex;
    align-items: center;
    gap: 14px;
    white-space: nowrap;
  }
  .tick {
    display: grid;
    margin-left: auto;
    color: var(--accent);
  }
  .tick.off {
    visibility: hidden;
  }
  @container main (max-width: 720px) {
    .label {
      display: none;
    }
  }
</style>
