<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Datei gibt es schon: zeigen, wo sie liegt, und fragen statt still zu überspringen.
  import { dl } from "$lib/downloads.svelte";
  import ConfirmDialog from "./ConfirmDialog.svelte";

  let ask: ConfirmDialog;
  /** abgewählt: nicht noch einmal laden */
  let skip = $state<number[]>([]);

  const list = $derived(dl.duplicates);
  const many = $derived(list.length > 1);
  const chosen = $derived(list.filter((d) => !skip.includes(d.id)).map((d) => d.id));

  $effect(() => {
    if (list.length) ask.show();
  });

  function toggle(id: number) {
    skip = skip.includes(id) ? skip.filter((x) => x !== id) : [...skip, id];
  }
</script>

<ConfirmDialog
  bind:this={ask}
  title={many ? tr("{n} Dateien hast du schon", { n: list.length }) : tr("Diese Datei hast du schon")}
  confirm={many ? tr("{n} trotzdem neu laden", { n: chosen.length }) : tr("Trotzdem neu laden")}
  cancel={tr("Nicht laden")}
  disabled={!chosen.length}
  onconfirm={() => void dl.redownload(chosen)}
  onclose={() => {
    dl.duplicates = [];
    skip = [];
  }}
>
  <ul>
    {#each list as d (d.id)}
      <li>
        {#if many}
          <input type="checkbox" checked={!skip.includes(d.id)} onchange={() => toggle(d.id)} aria-label={tr("{name} neu laden", { name: d.filename })} />
        {/if}
        <div>
          <strong>{d.filename}</strong>
          <span>{tr("Liegt hier: {path}", { path: d.path })}</span>
        </div>
        <button class="btn" type="button" onclick={() => dl.showInFolder(d.id)}>{tr("Zeigen")}</button>
      </li>
    {/each}
  </ul>
  <p class="hint">{tr("Beim Neuladen wird die alte Datei ersetzt, sobald die neue fertig ist.")}</p>
</ConfirmDialog>

<style>
  ul {
    display: grid;
    gap: 10px;
    max-height: 45vh;
    margin: 4px 0;
    padding: 0;
    overflow-y: auto;
    list-style: none;
  }
  li {
    display: flex;
    align-items: center;
    gap: 10px;
  }
  li div {
    display: grid;
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }
  input {
    accent-color: var(--accent);
  }
  span,
  .hint {
    font-size: 12.5px;
    color: var(--text-dim);
  }
</style>
