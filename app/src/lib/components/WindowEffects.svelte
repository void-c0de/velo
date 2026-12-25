<script module lang="ts">
  import { invoke } from "@tauri-apps/api/core";
  import type { LookSettings } from "$lib/themes/blocks";

  type Support = { available: boolean; reason: string | null };

  const EFFECTS: { key: "wobble" | "genie" | "burn"; label: string }[] = [
    { key: "wobble", label: "Wackeln beim Ziehen" },
    { key: "genie", label: "Flaschengeist beim Minimieren" },
    { key: "burn", label: "Verbrennen beim Schließen" },
  ];
</script>

<script lang="ts">
  // Drei Schalter für die Fenster-Effekte. Sie gehören zu keinem Theme und sind ab Werk aus.
  import { tr, trm } from "$lib/i18n.svelte";
  import { theme } from "$lib/themes/theme.svelte";

  /** null: Antwort steht noch aus */
  let support = $state<Support | null>(null);
  const off = $derived(!support?.available);

  $effect(() => {
    invoke<Support | null>("window_effects").then(
      (s) => (support = s ?? { available: false, reason: null }),
      () => (support = { available: false, reason: null }),
    );
  });

  function set(key: (typeof EFFECTS)[number]["key"], on: boolean) {
    theme.change({ [key]: on } as Partial<LookSettings>);
    theme.flush(); // Ausschalten gilt sofort, auch im Rust-Teil
  }
</script>

<div class="effects" role="group" aria-label={tr("Fenster-Effekte")}>
  {#each EFFECTS as e}
    <label class="check" class:off>
      <span>{tr(e.label)}</span>
      <input type="checkbox" checked={theme.settings[e.key]} disabled={off} onchange={(ev) => set(e.key, ev.currentTarget.checked)} />
    </label>
  {/each}
  <p>
    {#if support && off}
      {support.reason ? trm(support.reason) : tr("Fenster-Effekte gehen auf diesem PC nicht.")}
    {:else}
      {tr("Bei hoher Last lässt Velo die Effekte von selbst weg.")}
    {/if}
  </p>
</div>

<style>
  .effects {
    display: flex;
    flex-direction: column;
  }
  .check {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 14px;
    min-height: 34px;
    color: var(--text);
    cursor: pointer;
  }
  .check input {
    flex: none;
    width: 16px;
    height: 16px;
    margin: 0;
    accent-color: var(--accent);
    cursor: inherit;
  }
  .check.off {
    color: var(--text-faint);
    cursor: default;
  }
  p {
    margin: 6px 0 0;
    font-size: 12px;
    line-height: 1.4;
    color: var(--text-dim);
  }
</style>
