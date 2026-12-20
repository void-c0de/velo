<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  // Rückfrage, bevor „Neu laden“ schon Geladenes verwirft. Öffnet sich mit `dl.reloadAsk`.
  import { dl } from "$lib/downloads.svelte";
  import { reloadText } from "$lib/removal";
  import ConfirmDialog from "./ConfirmDialog.svelte";

  let ask: ConfirmDialog;

  const items = $derived(dl.items.filter((i) => dl.reloadAsk?.includes(i.id)));
  const text = $derived(items.length ? reloadText(items) : null);

  $effect(() => {
    if (dl.reloadAsk) ask.show();
  });
</script>

<ConfirmDialog
  bind:this={ask}
  title={text?.title ?? ""}
  confirm={tr("Neu laden")}
  disabled={!text}
  onconfirm={() => dl.confirmReload()}
  onclose={() => (dl.reloadAsk = null)}
>
  {#each text?.lines ?? [] as line}<p>{line}</p>{/each}
</ConfirmDialog>
