<script lang="ts">
  // Browser-Erweiterung einrichten. Velo öffnet nur Datei oder Ordner, installiert wird im Browser.
  import { invoke } from "@tauri-apps/api/core";
  import { dl } from "$lib/downloads.svelte";
  import { report } from "$lib/errors";
  import { extension, type BrowserView } from "$lib/extension.svelte";
  import { i18n, tr } from "$lib/i18n.svelte";
  import Icon from "./Icon.svelte";

  /** Seite mit den Erweiterungen. Öffnen kann sie nur der Nutzer selbst. */
  const PAGES: Record<string, string> = { edge: "edge://extensions", brave: "brave://extensions", opera: "opera://extensions", vivaldi: "vivaldi://extensions" };

  let open = $state<string | null>(null);
  let busy = $state(false);
  const status = $derived(extension.status);

  $effect(() => void extension.refresh());

  const seen = (b: BrowserView) => {
    if (!b.seen) return tr("noch nicht verbunden");
    const time = new Date(b.seen.at * 1000).toLocaleDateString(i18n.locale);
    return b.seen.version ? tr("Version {version}, zuletzt gemeldet am {time}", { version: b.seen.version, time }) : tr("zuletzt gemeldet am {time}", { time });
  };

  async function openFirefox() {
    if (busy) return;
    busy = true;
    try {
      await invoke("open_in_firefox");
      open = "firefox";
    } catch (e) {
      dl.toast("error", report(e));
    } finally {
      busy = false;
    }
  }
</script>

{#snippet copyable(text: string, done: string, label: string)}
  <button class="path" title={label} aria-label={`${label}: ${text}`} onclick={() => dl.copy(text, done)}><span>{text}</span><Icon name="copy" size={13} /></button>
{/snippet}

<section id="extension-settings">
  <h3>{tr("Browser-Erweiterung")}</h3>
  <p class="about">{tr("Mit der Erweiterung übernimmt Velo Downloads aus deinem Browser. Du findest sie dort auch im Rechtsklickmenü: „Mit Velo laden“.")} {tr("Einmal eingerichtet, aktualisiert sie sich selbst.")}</p>
  {#if status}
    {#each status.browsers as b (b.id)}
      <div class="browser">
        <span class="dot" class:ok={b.seen}></span>
        <span class="name">{b.name}</span>
        <span class="state">{seen(b)}{#if b.outdated}&nbsp;· {tr("neuere Version verfügbar")}{/if}</span>
        {#if extension.installable(b)}
          {#if b.id === "firefox"}
            <button class="btn" disabled={busy} onclick={openFirefox}>{tr("In Firefox öffnen")}</button>
          {:else}
            <button class="btn" aria-expanded={open === b.id} aria-controls="steps-{b.id}" onclick={() => (open = open === b.id ? null : b.id)}>{tr("Anleitung")}</button>
          {/if}
        {/if}
      </div>
      {#if open === b.id && b.id === "firefox"}
        <p class="about" role="status">{tr("Firefox fragt jetzt nach. Klicke dort auf „Hinzufügen“.")}</p>
      {:else if open === b.id && status.folder}
        {@const folder = status.folder}
        <ol id="steps-{b.id}">
          <li>{tr("Kopiere diese Adresse und öffne sie in {name}:", { name: b.name })} {@render copyable(PAGES[b.id] ?? "chrome://extensions", tr("Adresse kopiert"), tr("Adresse kopieren"))}</li>
          <li>{tr("Schalte dort den Entwicklermodus ein.")}</li>
          <li>{tr("Klicke auf „Entpackte Erweiterung laden“ und wähle diesen Ordner:")} {@render copyable(folder, tr("Pfad kopiert"), tr("Pfad kopieren"))}</li>
        </ol>
        <div class="actions"><button class="btn" onclick={() => dl.openFolder(folder)}><Icon name="folder" size={14} />{tr("Ordner zeigen")}</button></div>
      {/if}
    {:else}
      <p class="about">{tr("Velo hat keinen passenden Browser gefunden. Die Erweiterung gibt es für Firefox, Chrome, Edge, Brave, Opera und Vivaldi.")}</p>
    {/each}
    {#if status.browsers.length && !extension.available}
      <p class="about">{tr("Diese Fassung von Velo bringt die Erweiterung nicht mit. Der Installer enthält sie.")}</p>
    {/if}
  {/if}
</section>

<style>
  section { display: grid; gap: 8px; }
  h3, p { margin: 0; }
  .about {
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--text-dim);
  }
  .browser {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 32px;
  }
  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--text-faint);
  }
  .dot.ok {
    background: var(--ok);
  }
  .name {
    font-weight: 600;
  }
  .state {
    flex: 1;
    min-width: 0;
    font-size: 12px;
    color: var(--text-dim);
  }
  ol {
    display: grid;
    gap: 8px;
    margin: 0;
    padding-left: 34px;
    font-size: 12.5px;
    color: var(--text-dim);
  }
  .path {
    display: flex;
    align-items: center;
    gap: 8px;
    max-width: 100%;
    margin-top: 4px;
    padding: 5px 9px;
    border-radius: 7px;
    text-align: left;
    color: var(--text);
    background: var(--fill-2);
  }
  .path:hover {
    background: var(--fill-3);
  }
  .path span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .path :global(svg) {
    flex: none;
  }
  .actions {
    display: flex;
    padding-left: 34px;
  }
</style>
