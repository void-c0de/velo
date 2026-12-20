<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Rückfrage, bevor beim Entfernen Daten verloren gehen. Öffnet sich mit `dl.removal`.
  import { dl } from "$lib/downloads.svelte";
  import { removalText } from "$lib/removal";
  import ConfirmDialog from "./ConfirmDialog.svelte";

  let ask: ConfirmDialog;
  let permanent = $state(false);

  const text = $derived(dl.removalItems.length ? removalText(dl.removalItems, !!dl.removal?.files) : null);
  const label = $derived(
    tr(!text || !dl.removal?.files ? "Entfernen" : !text.trashable ? "Löschen" : permanent ? "Endgültig löschen" : "In den Papierkorb"),
  );

  $effect(() => {
    if (!dl.removal) return;
    permanent = false;
    ask.show();
  });
</script>

<ConfirmDialog
  bind:this={ask}
  title={text?.title ?? ""}
  confirm={label}
  disabled={!text}
  onconfirm={() => dl.confirmRemoval(permanent)}
  onclose={() => (dl.removal = null)}
>
  {#each text?.lines ?? [] as line}<p>{line}</p>{/each}
  {#if text?.trashable}
    <label>
      <input type="checkbox" bind:checked={permanent} aria-describedby="trash-hint" />
      {tr("Endgültig löschen (macht sofort Platz frei)")}
    </label>
    <p class="hint" id="trash-hint">{tr("Im Papierkorb belegt die Datei weiter Platz.")}</p>
  {/if}
</ConfirmDialog>

<style>
  label {
    display: flex;
    align-items: center;
    gap: 8px;
    margin-top: 8px;
  }
  label input {
    accent-color: var(--accent);
  }
  .hint {
    padding-left: 24px;
    font-size: 12.5px;
    color: var(--text-dim);
  }
</style>
