<script lang="ts">
  import { tr, trn } from "$lib/i18n.svelte";
  // Über der Liste: laufende Umzüge und volle Laufwerke.
  import { slide } from "svelte/transition";
  import { dl } from "$lib/downloads.svelte";
  import { fullDrives } from "$lib/space";
  import Icon from "./Icon.svelte";

  const reduced = matchMedia("(prefers-reduced-motion: reduce)").matches;
  const anim = { duration: reduced ? 0 : 180 };

  const now = $derived(dl.files.moves.find((m) => m.active));
  const name = $derived(dl.items.find((i) => i.id === now?.id)?.filename ?? "");
  const waiting = $derived(dl.files.moves.length - (now ? 1 : 0));
  const full = $derived(fullDrives(dl.items).map((f) => ({ ...f, ids: f.ids.filter((id) => !dl.files.isMoving(id)) })).filter((f) => f.ids.length));
</script>

{#if dl.files.moves.length || full.length}
  <section class="files" aria-label={tr("Dateien")} transition:slide={anim}>
    {#if dl.files.moves.length}
      <div class="line">
        <Icon name="folder" size={14} />
        <span class="name" title={name}>{name}</span>
        <span class="status num">{now ? dl.files.text(now.id) : tr("Wartet aufs Verschieben")}{waiting && now ? ` · ${tr("und {n} weitere", { n: waiting })}` : ""}</span>
        <button class="mini" onclick={() => dl.files.cancel(dl.files.moves.map((m) => m.id))}>{tr("Abbrechen")}</button>
      </div>
    {/if}
    {#each full as f (f.drive)}
      <div class="line full" role="status">
        <Icon name="alert" size={14} />
        <span class="status">{trn(f.ids.length, "{drive} ist voll, {n} Download wartet", "{drive} ist voll, {n} Downloads warten", { drive: f.drive })}</span>
        <button class="mini" onclick={() => dl.files.askMove(f.ids)}>{tr("Verschieben nach …")}</button>
        <button class="mini" onclick={() => dl.showInFolder(f.ids[0])}>{tr("Ordner öffnen")}</button>
      </div>
    {/each}
  </section>
{/if}

<style>
  .files {
    margin: 0 16px 10px 6px;
    padding: 8px 12px;
    border-radius: 12px;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    font-size: 12.5px;
  }
  .line {
    display: flex;
    align-items: center;
    gap: 10px;
    min-height: 28px;
  }
  .full {
    color: var(--warn);
  }
  .name {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .status {
    flex: 1;
    color: var(--text-dim);
  }
  .full .status {
    color: var(--text);
  }
  button {
    flex: none;
    white-space: nowrap;
    padding: 3px 9px;
    border-radius: 7px;
    color: var(--text-dim);
    background: var(--fill-2);
  }
  button:hover {
    color: var(--text);
  }
</style>
