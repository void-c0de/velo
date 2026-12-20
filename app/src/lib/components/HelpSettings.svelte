<script lang="ts">
  // Fehlerprotokoll ansehen, für Hilfe kopieren, leeren. Verschickt wird nie etwas.
  import { invoke } from "@tauri-apps/api/core";
  import { tick } from "svelte";
  import { dl } from "$lib/downloads.svelte";
  import { report } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";

  /** null: zugeklappt */
  let text = $state<string | null>(null);
  let busy = $state(false);
  let box = $state<HTMLElement>();
  let ask: ConfirmDialog;

  async function run(work: () => Promise<void>) {
    if (busy) return;
    busy = true;
    try {
      await work();
    } catch (e) {
      dl.toast("error", report(e));
    } finally {
      busy = false;
    }
  }

  const read = () => invoke<string>("read_log");

  const toggle = () =>
    run(async () => {
      text = text === null ? await read() : null;
      await tick();
      // Das Neueste steht unten
      if (box) box.scrollTop = box.scrollHeight;
    });

  const copy = () =>
    run(async () => {
      const log = await read();
      if (log.trim()) await dl.copy(log, tr("Protokoll kopiert"));
      else dl.toast("info", tr("Das Protokoll ist leer"));
    });

  const clear = () =>
    run(async () => {
      await invoke("clear_log");
      if (text !== null) text = await read();
      dl.toast("success", tr("Protokoll geleert"));
    });
</script>

<section>
  <h3>{tr("Hilfe")}</h3>
  <p>{tr("Velo schreibt Fehler in ein Protokoll auf diesem PC. Dateinamen, Ordner, Passwörter und vollständige Adressen stehen nicht darin, nur der Name des Servers. Velo verschickt es nie.")}</p>
  <div class="actions">
    <button class="btn" disabled={busy} aria-expanded={text !== null} aria-controls="log-text" onclick={toggle}>{tr(text === null ? "Protokoll anzeigen" : "Protokoll ausblenden")}</button>
    <button class="btn" disabled={busy} onclick={copy}>{tr("Für Hilfe kopieren")}</button>
    <button class="btn" disabled={busy} onclick={() => ask.show()}>{tr("Leeren")}</button>
  </div>
  {#if text !== null}
    <!-- Mit der Tastatur zu rollen -->
    <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
    <pre id="log-text" tabindex="0" role="region" aria-label={tr("Protokoll")} bind:this={box}>{text.trim() || tr("Das Protokoll ist leer")}</pre>
  {/if}
</section>

<ConfirmDialog bind:this={ask} title={tr("Protokoll leeren?")} confirm={tr("Leeren")} onconfirm={clear}>
  <p>{tr("Bisherige Fehler lassen sich danach nicht mehr nachsehen.")}</p>
</ConfirmDialog>

<style>
  section { display: grid; gap: 8px; }
  h3 { margin: 0; }
  section > p {
    margin: 0;
    font-size: 12.5px;
    line-height: 1.45;
    color: var(--text-dim);
  }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
  pre {
    max-height: 240px;
    margin: 0;
    padding: 10px 12px;
    overflow: auto;
    border-radius: 9px;
    font: 11.5px/1.5 Consolas, monospace;
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    user-select: text;
    color: var(--text-dim);
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
</style>
