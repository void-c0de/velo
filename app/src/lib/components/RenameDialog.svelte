<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Neuer Name im selben Ordner. Öffnet sich mit `dl.files.renaming`.
  import { dl } from "$lib/downloads.svelte";

  const uid = $props.id();
  let dialog: HTMLDialogElement;
  let input: HTMLInputElement;
  let name = $state("");
  let error = $state<string | null>(null);
  let busy = $state(false);

  $effect(() => {
    const id = dl.files.renaming;
    if (id === null || dialog.open) return;
    const old = dl.items.find((i) => i.id === id)?.filename ?? "";
    name = input.value = old;
    error = null;
    dialog.showModal();
    input.focus();
    // Die Endung bleibt meist, wie sie ist
    const dot = old.lastIndexOf(".");
    input.setSelectionRange(0, dot > 0 ? dot : old.length);
  });

  async function submit(event: SubmitEvent) {
    event.preventDefault();
    const id = dl.files.renaming;
    if (id === null || busy) return;
    busy = true;
    error = await dl.files.rename(id, name);
    busy = false;
    if (error) input.focus();
    else dialog.close();
  }
</script>

<dialog bind:this={dialog} aria-labelledby={uid} onclose={() => (dl.files.renaming = null)}>
  <form onsubmit={submit}>
    <h2 id={uid}>{tr("Umbenennen")}</h2>
    <input bind:this={input} bind:value={name} aria-label={tr("Neuer Name")} aria-invalid={!!error} aria-describedby="{uid}-error" spellcheck="false" />
    <p id="{uid}-error" class="error" role="alert">{error ?? ""}</p>
    <footer>
      <button class="btn" type="button" onclick={() => dialog.close()}>{tr("Abbrechen")}</button>
      <button class="btn primary" type="submit" disabled={busy || !name.trim()}>{tr("Umbenennen")}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(460px, calc(100vw - 32px));
    padding: 24px;
    color: var(--text);
    background: var(--pop-2);
    border: 1px solid var(--stroke-2);
    border-radius: var(--radius-lg);
  }
  dialog::backdrop {
    background: var(--scrim);
  }
  form {
    display: grid;
    gap: 10px;
  }
  h2,
  p {
    margin: 0;
  }
  input {
    height: 34px;
    padding: 0 10px;
    border: 1px solid var(--stroke-2);
    border-radius: 8px;
    font: inherit;
    color: var(--text);
    background: var(--fill-2);
    user-select: text;
  }
  .error {
    color: var(--bad);
    overflow-wrap: anywhere;
  }
  .error:empty {
    display: none;
  }
  footer {
    display: flex;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 6px;
  }
</style>
