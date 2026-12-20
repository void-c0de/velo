<script lang="ts">
  import { report } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import { invoke } from "@tauri-apps/api/core";

  let configured = $state<boolean | null>(null);
  let busy = $state(false);
  let apiKey = $state("");
  let error = $state("");

  $effect(() => {
    invoke<boolean>("has_pixeldrain_account")
      .then((saved) => (configured = saved))
      .catch((e) => (error = report(e)));
    return () => { apiKey = ""; };
  });

  async function change(action: "save" | "remove") {
    if (busy) return;
    busy = true;
    error = "";
    try {
      if (action === "save") {
        await invoke("save_pixeldrain_account", { apiKey });
        configured = true;
      } else {
        await invoke("remove_pixeldrain_account");
        configured = false;
      }
    } catch (e) {
      error = report(e);
    } finally {
      apiKey = "";
      busy = false;
    }
  }
</script>

<section>
  <h3>{tr("Filehoster-Konten")}</h3>
  <p>Pixeldrain {configured ? `· ${tr("Schlüssel gespeichert")}` : ""}</p>
  <form onsubmit={(e) => { e.preventDefault(); void change("save"); }}>
    <label>
      {tr("Pixeldrain-API-Schlüssel")}
      <input type="password" maxlength="512" autocomplete="off" disabled={busy} bind:value={apiKey} />
    </label>
    <div class="actions">
      {#if configured}
        <button class="btn" type="button" disabled={busy} onclick={() => change("remove")}>{tr("Konto entfernen")}</button>
      {/if}
      <button class="btn primary" type="submit" disabled={busy || !apiKey.trim()}>
        {tr(busy ? "Bitte warten …" : "Konto verbinden")}
      </button>
    </div>
  </form>
  {#if error}<p role="alert">{error}</p>{/if}
</section>

<style>
  section, form, label { display: grid; gap: 8px; }
  h3, p { margin: 0; }
  p[role="alert"] { color: var(--bad); }
  input {
    width: 100%;
    padding: 8px 10px;
    color: inherit;
    background: var(--fill-2);
    border: 1px solid var(--stroke-2);
    border-radius: var(--radius);
  }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
</style>
