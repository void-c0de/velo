<script lang="ts">
  import { explain } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import { updates } from "$lib/updates.svelte";
</script>

<section>
  <h3>Updates</h3>

  {#if updates.error}
    <p role="alert">{explain(updates.error)}</p>
  {:else if updates.phase === "checking"}
    <p role="status">{tr("Suche nach Updates …")}</p>
  {:else if updates.phase === "installing"}
    <p role="status">{tr("Velo lädt und prüft das Update …")}</p>
  {:else if updates.status?.available}
    <p role="status">{tr("Velo {version} ist verfügbar.", { version: updates.status.available })}</p>
  {:else if updates.status}
    <p role="status">{tr("Velo {version} ist auf dem neuesten Stand.", { version: updates.status.current })}</p>
  {/if}

  <div class="actions">
    {#if updates.status?.available}
      <button class="btn primary" disabled={updates.phase !== "idle"} onclick={() => updates.install()}>
        {tr("Installieren und neu starten")}
      </button>
    {/if}
    <button class="btn" disabled={updates.phase !== "idle"} onclick={() => updates.check()}>
      {tr("Nach Updates suchen")}
    </button>
  </div>
</section>

<style>
  section { display: grid; gap: 8px; }
  h3, p { margin: 0; }
  p { color: var(--text-dim); }
  p[role="alert"] { color: var(--bad); }
  .actions { display: flex; flex-wrap: wrap; gap: 8px; }
</style>
