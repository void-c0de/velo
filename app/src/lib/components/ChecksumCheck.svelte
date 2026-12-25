<script lang="ts">
  import { report } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import { invoke } from "@tauri-apps/api/core";

  let { id }: { id: number } = $props();

  const LENGTHS: Record<string, string> = { "64": "sha256", "40": "sha1", "32": "md5", "8": "crc32" };
  let algorithm = $state("sha256");
  let expected = $state("");
  let busy = $state(false);
  let error = $state("");
  let result = $state<{ value: string; matches: boolean | null } | null>(null);

  // Das Verfahren ergibt sich aus der Länge der eingefügten Summe
  function detect() {
    algorithm = LENGTHS[String(expected.trim().length)] ?? algorithm;
    result = null;
  }

  async function check(event: SubmitEvent) {
    event.preventDefault();
    busy = true;
    error = "";
    result = null;
    try {
      result = await invoke("check_file", { id, algorithm, expected: expected || null });
    } catch (e) {
      error = report(e);
    } finally {
      busy = false;
    }
  }
</script>

<form onsubmit={check}>
  <label for="checksum-{id}">{tr("Prüfsumme")}</label>
  <input id="checksum-{id}" bind:value={expected} oninput={detect} placeholder={tr("Summe von der Webseite (optional)")} spellcheck="false" />
  <div class="line">
    <select bind:value={algorithm} onchange={() => (result = null)} aria-label={tr("Verfahren")}>
      <option value="sha256">SHA-256</option>
      <option value="sha1">SHA-1</option>
      <option value="md5">MD5</option>
      <option value="crc32">CRC32</option>
    </select>
    <button class="mini" type="submit" disabled={busy}>{tr(busy ? "Prüfe …" : "Prüfen")}</button>
  </div>
  <div role="status">
    {#if error}<p class="bad">{error}</p>{/if}
    {#if result}
      {#if result.matches === true}<p class="ok">{tr("Stimmt überein, Datei ist unverändert.")}</p>{/if}
      {#if result.matches === false}<p class="bad">{tr("Stimmt nicht überein. Datei beschädigt oder verändert.")}</p>{/if}
      <code>{result.value}</code>
    {/if}
  </div>
</form>

<style>
  form { display: grid; gap: 8px; }
  label { font-size: 11.5px; letter-spacing: 0.04em; text-transform: uppercase; color: var(--text-faint); }
  input, select { height: 32px; min-width: 0; padding: 0 10px; border: 1px solid var(--stroke-2); border-radius: 8px; background: var(--fill-2); color: var(--text); }
  option { background: var(--dialog); }
  .line { display: flex; gap: 8px; }
  button { height: 32px; padding: 0 12px; border-radius: 8px; background: var(--fill-2); box-shadow: inset 0 0 0 1px var(--stroke); }
  button:hover { background: var(--fill-3); }
  p { margin: 0 0 6px; font-size: 12.5px; }
  .ok { color: var(--ok); }
  .bad { color: var(--bad); }
  code { font-size: 11.5px; color: var(--text-dim); overflow-wrap: anywhere; user-select: text; }
</style>
