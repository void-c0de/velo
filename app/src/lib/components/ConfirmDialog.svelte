<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Rückfrage vor einem Schritt, der sich nicht nebenbei zurücknehmen lässt.
  import type { Snippet } from "svelte";

  let { title, confirm, cancel = tr("Abbrechen"), disabled = false, onconfirm, onclose, children }: {
    title: string;
    confirm: string;
    cancel?: string;
    disabled?: boolean;
    onconfirm: () => void;
    /** nach jedem Schließen, auch nach „Ja“ */
    onclose?: () => void;
    children: Snippet;
  } = $props();

  const uid = $props.id();
  let dialog: HTMLDialogElement;
  let back: HTMLButtonElement;

  export function show() {
    if (dialog.open) return;
    dialog.showModal();
    // Sonst bekäme das erste Element den Fokus, etwa das Kästchen „Endgültig löschen“
    back.focus();
  }

  function submit(event: SubmitEvent) {
    event.preventDefault();
    dialog.close();
    onconfirm();
  }
</script>

<!-- Das Ereignis kommt verzögert: Ist inzwischen wieder offen, gehört es zur alten Frage -->
<dialog bind:this={dialog} aria-labelledby={uid} onclose={() => dialog.open || onclose?.()}>
  <form onsubmit={submit}>
    <h2 id={uid}>{title}</h2>
    {@render children()}
    <footer>
      <button class="btn" type="button" bind:this={back} onclick={() => dialog.close()}>{cancel}</button>
      <button class="btn primary" type="submit" {disabled}>{confirm}</button>
    </footer>
  </form>
</dialog>

<style>
  dialog {
    width: min(420px, calc(100vw - 32px));
    padding: 24px;
    color: var(--text);
    background: var(--dialog);
    border: 1px solid var(--stroke-2);
    border-radius: var(--radius-lg);
  }
  dialog::backdrop {
    background: rgb(0 0 0 / 55%);
  }
  form {
    display: grid;
    gap: 8px;
  }
  h2,
  form :global(p) {
    margin: 0;
    overflow-wrap: anywhere;
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: 8px;
    margin-top: 12px;
  }
</style>
