<script lang="ts">
  // Leiste „Aussehen anpassen“ am rechten Rand. Kein Dialog: Velo bleibt daneben sichtbar und bedienbar.
  import { onMount, tick } from "svelte";
  import { cubicOut } from "svelte/easing";
  import { fly } from "svelte/transition";
  import { dl } from "$lib/downloads.svelte";
  import { dialogOpen, isTyping } from "$lib/focus";
  import { tr, trn } from "$lib/i18n.svelte";
  import { reduced } from "$lib/motion";
  import { GROUPS, type LookSettings, type SavedLook } from "$lib/themes/blocks";
  import { pick } from "$lib/themes/pick.svelte";
  import { resolve } from "$lib/themes/resolve";
  import { theme } from "$lib/themes/theme.svelte";
  import type { WindowEffect } from "$lib/types";
  import Icon from "./Icon.svelte";
  import PartPicker from "./PartPicker.svelte";
  import ThemeCard from "./ThemeCard.svelte";
  import WindowEffects from "./WindowEffects.svelte";

  let { inert = false }: { inert?: boolean } = $props();

  const EFFECTS: { v: WindowEffect; l: string; d: string }[] = [
    { v: "mica", l: "Mica", d: "Ruhig, Farben vom Hintergrundbild" },
    { v: "mica-alt", l: "Mica Alt", d: "Kräftigere Farben" },
    { v: "acrylic", l: "Acrylic", d: "Durchsichtig, Desktop verwischt" },
  ];
  const MOTION: { v: LookSettings["motion"]; l: string }[] = [
    { v: "full", l: "Voll" },
    { v: "calm", l: "Ruhig" },
    { v: "still", l: "Standbild" },
  ];
  const COLORS = ["#7c9cff", "#4aa8ff", "#22c3d6", "#2fc98a", "#a4cf3a", "#f2b632", "#ff8a4c", "#ff5f6d", "#ff6fb1", "#b07cff"];

  let rail: HTMLElement;
  let scroller: HTMLElement;
  let nameInput: HTMLInputElement;
  let name = $state("");
  /** Eigenes Theme, dessen Löschen noch einen zweiten Klick braucht */
  let doomed = $state<string | null>(null);
  let marked = $state<string | null>(null);

  const moving = $derived(["aurora", "prisma", "rain"].includes(theme.settled.scene));
  const ownColor = $derived(theme.swapped.includes("accent") ? theme.settings.own.accent! : null);
  const taken = $derived(theme.settings.saved.some((s) => s.name === name.trim()));

  onMount(() => {
    const before = document.activeElement as HTMLElement | null;
    rail.focus({ preventScroll: true });
    return () => {
      theme.preview("accent", null);
      theme.flush();
      pick.stop();
      pick.block = null;
      const now = document.activeElement;
      if ((!now || now === document.body || rail?.contains(now)) && before?.isConnected) before.focus({ preventScroll: true });
    };
  });

  function close() {
    theme.customizing = false;
  }

  function onKey(e: KeyboardEvent) {
    if (e.key !== "Escape" || inert || dialogOpen()) return;
    // Esc im Suchfeld leert die Suche
    if (isTyping(e) && !rail.contains(e.target as Node)) return;
    e.preventDefault();
    e.stopPropagation();
    if (pick.active) pick.stop();
    else if (doomed) doomed = null;
    else close();
  }

  // In der App angetippt: hier zu diesem Baustein
  $effect(() => {
    const block = pick.block;
    void pick.count; // auch zweimal dasselbe Teil
    if (!block) return;
    marked = block;
    void tick().then(() => rail?.querySelector(`[data-part="${block}"]`)?.scrollIntoView({ block: "center", behavior: reduced() ? "auto" : "smooth" }));
    const t = setTimeout(() => (marked = null), 2600);
    return () => clearTimeout(t);
  });

  let tinted: string | null = null;
  function tint(color: string | null) {
    if (color === tinted) return;
    tinted = color;
    theme.preview("accent", color);
  }

  function choose(e: Event, id: string) {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    theme.choose(id, { x: r.x + r.width / 2, y: r.y + r.height / 2 });
  }

  function save(e: SubmitEvent) {
    e.preventDefault();
    theme.save(name);
    name = "";
    nameInput.focus({ preventScroll: true }); // der Knopf ist jetzt gesperrt und verlöre den Fokus
  }

  function remove(look: SavedLook) {
    if (doomed !== look.name) return void (doomed = look.name);
    doomed = null;
    theme.remove(look.name);
    rail.focus({ preventScroll: true });
  }

  /** Der Knopf verschwindet dabei, der Fokus bleibt in der Leiste */
  function reset() {
    theme.reset();
    rail.focus({ preventScroll: true });
  }

  const jump = (i: number) => scroller.querySelector(`[data-group="${i}"]`)?.scrollIntoView({ block: "start", behavior: reduced() ? "auto" : "smooth" });
</script>

<svelte:window onkeydowncapture={onKey} />

<!-- Schrift und Abstände der Leiste stehen fest, sonst liefe sie beim Ausprobieren unter dem Zeiger weg -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex -->
<section class="rail" data-pick-ignore bind:this={rail} {inert} tabindex="-1" aria-label={tr("Aussehen anpassen")} data-font="system" data-density="normal" transition:fly={{ x: 380, duration: reduced() ? 0 : 320, easing: cubicOut, opacity: 1 }}>
  <header>
    <h2>{tr("Aussehen")}</h2>
    <button class="btn" aria-pressed={pick.active} class:on={pick.active} title={tr("Klick danach in Velo auf das, was du ändern willst")} onclick={() => (pick.active ? pick.stop() : pick.start())}>
      <Icon name="open" size={14} />{tr("Teil antippen")}
    </button>
    <button class="icon-btn" aria-label={tr("Schließen")} title={tr("Schließen (Esc)")} onclick={close}><Icon name="close" /></button>
  </header>
  <div class="tabs">
    <button onclick={() => scroller.scrollTo({ top: 0, behavior: reduced() ? "auto" : "smooth" })}>{tr("Themes")}</button>
    {#each GROUPS as g, i (g.title)}<button onclick={() => jump(i)}>{tr(g.title)}</button>{/each}
  </div>

  <div class="scroll" bind:this={scroller}>
    <div class="group first">
      <p class="hint">{tr("Ein Theme ist nur der Anfang. Jedes Teil darunter kannst du einzeln tauschen, deine Wahl bleibt auch beim Themewechsel.")}</p>
      <div class="themes" role="radiogroup" aria-label={tr("Themes")}>
        {#each theme.presets as p (p.id)}
          {@const on = resolve(theme.settings).theme === p.id}
          <label class="card" class:sel={on} title={tr(p.text)}>
            <input type="radio" name="look-theme" checked={on} onchange={(e) => choose(e, p.id)} />
            <ThemeCard blocks={p.blocks} />
            <span class="text">{p.name}</span>
          </label>
        {/each}
      </div>

      <h3>{tr("Eigene Themes")}</h3>
      {#if theme.settings.saved.length}
        <div class="themes">
          {#each theme.settings.saved as s (s.name)}
            {@const r = resolve(s)}
            <div class="card" class:sel={theme.uses(s)}>
              <button class="load" aria-pressed={theme.uses(s)} aria-label={tr("{name} laden", { name: s.name })} onclick={() => theme.load(s)}><ThemeCard blocks={r.blocks} accent={r.accent} /></button>
              <span class="text saved">
                <span class="own-name" title={s.name}>{s.name}</span>
                <button class="bin" class:sure={doomed === s.name} aria-label={tr(doomed === s.name ? "{name} wirklich löschen" : "{name} löschen", { name: s.name })} onclick={() => remove(s)} onblur={() => doomed === s.name && (doomed = null)}>
                  {#if doomed === s.name}{tr("Löschen?")}{:else}<Icon name="trash" size={13} />{/if}
                </button>
              </span>
            </div>
          {/each}
        </div>
      {/if}
      <form class="save" onsubmit={save}>
        <input type="text" bind:this={nameInput} bind:value={name} maxlength="40" spellcheck="false" autocomplete="off" placeholder={tr("Name für die jetzige Mischung")} aria-label={tr("Name für die jetzige Mischung")} />
        <button class="btn" disabled={!name.trim()}>{tr(taken ? "Ersetzen" : "Speichern")}</button>
      </form>
    </div>

    {#each GROUPS as g, i (g.title)}
      <div class="group" data-group={i}>
        <h3>{tr(g.title)}</h3>
        {#each g.blocks as block (block)}
          <PartPicker {block} marked={marked === block} />
          {#if block === "palette"}{@render accent()}{/if}
          {#if block === "scene" && theme.settled.scene === "window"}
            {@render choices(tr("Art des Fensterglases"), EFFECTS, dl.settings?.window_effect, (v) => void dl.saveSettings({ window_effect: v as WindowEffect }))}
          {/if}
          {#if block === "scene" && moving}
            {@render choices(tr("Bewegung"), MOTION, theme.settings.motion, (v) => theme.change({ motion: v as LookSettings["motion"] }))}
          {/if}
        {/each}
      </div>
    {/each}

    <div class="group effects">
      <h3>{tr("Fenster-Effekte")}</h3>
      <WindowEffects />
    </div>
  </div>

  {#if theme.swapped.length}
    <footer>
      <span>{trn(theme.swapped.length, "{n} Teil selbst gewählt", "{n} Teile selbst gewählt")}</span>
      <button class="btn" onclick={reset}>{tr("Alles wie im Theme")}</button>
    </footer>
  {/if}
</section>

{#snippet accent()}
  <div class="accent" role="radiogroup" aria-labelledby="part-accent" data-part="accent">
    <div class="sub" id="part-accent">{tr("Akzentfarbe")}</div>
    <div class="dots">
      <label class="dot auto" data-palette={theme.settled.palette} data-tone={theme.settled.tone} title={tr("Wie im Theme")} onpointermove={() => tint("")} onpointerleave={() => tint(null)}>
        <input type="radio" name="part-accent" aria-label={tr("Wie im Theme")} checked={!ownColor} onchange={() => theme.accent(null)} />
      </label>
      {#each COLORS as c (c)}
        <label class="dot" style:--c={c} title={c} onpointermove={() => tint(c)} onpointerleave={() => tint(null)}>
          <input type="radio" name="part-accent" aria-label={c} checked={ownColor === c} onchange={() => theme.accent(c)} />
        </label>
      {/each}
      <label class="dot free" class:sel={ownColor && !COLORS.includes(ownColor)} style:--c={ownColor && !COLORS.includes(ownColor) ? ownColor : null} title={tr("Eigene Farbe")}>
        <input type="color" aria-label={tr("Eigene Farbe")} value={ownColor ?? "#7c9cff"} oninput={(e) => theme.accent(e.currentTarget.value)} />
        <Icon name="plus" size={13} />
      </label>
    </div>
  </div>
{/snippet}

{#snippet choices(title: string, list: { v: string; l: string; d?: string }[], now: string | undefined, set: (v: string) => void)}
  <div role="radiogroup" aria-label={title}>
    <div class="sub">{title}</div>
    <div class="seg">
      {#each list as o (o.v)}
        <label class:sel={now === o.v} title={o.d && tr(o.d)}>
          <input type="radio" name={title} checked={now === o.v} onchange={() => set(o.v)} />{tr(o.l)}
        </label>
      {/each}
    </div>
  </div>
{/snippet}

<style>
  .rail {
    position: fixed;
    z-index: 20;
    top: 46px;
    right: 8px;
    bottom: 8px;
    width: 340px;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    border-radius: 14px;
    outline: none;
    font: 13px/1.35 "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif;
    letter-spacing: normal;
    background: var(--dialog);
    box-shadow: 0 16px 44px color-mix(in srgb, var(--shade) 34%, transparent), inset 0 0 0 1px var(--stroke-2);
  }
  header {
    display: flex;
    align-items: center;
    gap: 6px;
    padding: 11px 10px 8px 16px;
  }
  h2 {
    flex: 1;
    margin: 0;
    font-size: 16px;
  }
  header .btn.on {
    color: var(--on-accent);
    background: var(--accent);
  }
  .tabs {
    display: flex;
    flex-wrap: wrap;
    gap: 2px;
    padding: 0 10px 8px;
    border-bottom: 1px solid var(--stroke);
  }
  .tabs button {
    height: 24px;
    padding: 0 7px;
    border-radius: 7px;
    font-size: 12px;
    color: var(--text-dim);
  }
  .tabs button:hover {
    color: var(--text);
    background: var(--fill-2);
  }
  .scroll {
    flex: 1;
    min-height: 0;
    overflow: hidden auto;
    scrollbar-gutter: stable;
    padding: 0 6px 18px 16px;
  }
  .group {
    display: grid;
    gap: 18px;
    padding-top: 20px;
  }
  .group.first {
    gap: 12px;
    padding-top: 12px;
  }
  h3 {
    margin: 0;
    font-size: 14.5px;
  }
  .group.first h3 {
    margin-top: 6px;
  }
  .group.effects {
    gap: 8px;
  }
  .hint {
    margin: 0;
    font-size: 12px;
    color: var(--text-dim);
  }
  .themes {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 10px;
  }
  .card {
    position: relative;
    display: block;
    min-width: 0;
  }
  .card > input {
    position: absolute;
    inset: 0;
    margin: 0;
    opacity: 0;
  }
  .load {
    display: block;
    width: 100%;
    border-radius: 8px;
  }
  .card::before {
    content: "";
    position: absolute;
    z-index: 1;
    inset: 0 0 auto;
    height: 92px;
    border-radius: 8px;
    pointer-events: none;
    box-shadow: 0 0 0 1px var(--stroke-2);
    transition: box-shadow 140ms var(--ease);
  }
  .card:hover::before {
    box-shadow: 0 0 0 1.5px var(--text-faint);
  }
  .card.sel::before {
    box-shadow: 0 0 0 1px var(--dialog), 0 0 0 3px var(--accent);
  }
  .card:has(> :focus-visible)::before {
    outline: 2px solid var(--text);
    outline-offset: 4px;
  }
  .text {
    display: block;
    margin-top: 6px;
    text-align: center;
    font-size: 12px;
    color: var(--text-dim);
  }
  .card.sel .text {
    font-weight: 600;
    color: var(--text);
  }
  .saved {
    display: flex;
    align-items: center;
    gap: 4px;
    height: 22px;
    text-align: left;
  }
  .own-name {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .bin {
    display: grid;
    place-items: center;
    flex: none;
    min-width: 22px;
    height: 22px;
    padding: 0 4px;
    border-radius: 6px;
    font-size: 11.5px;
    color: var(--text-faint);
  }
  .bin:is(:hover, .sure) {
    color: var(--bad);
    background: color-mix(in srgb, var(--bad) 14%, transparent);
  }
  .save {
    display: flex;
    gap: 6px;
  }
  .save input {
    flex: 1;
    min-width: 0;
    height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: 8px;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
    user-select: text;
  }
  .save input:focus {
    outline: none;
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .sub {
    margin-bottom: 7px;
    font-weight: 600;
  }
  .dots {
    display: grid;
    grid-template-columns: repeat(12, 1fr);
    gap: 5px;
  }
  .dot {
    position: relative;
    display: grid;
    place-items: center;
    aspect-ratio: 1;
    border-radius: 50%;
    background: var(--c, var(--fill-2));
    transition: scale 140ms var(--ease);
  }
  .dot:hover {
    scale: 1.14;
  }
  .dot.auto {
    background: linear-gradient(120deg, var(--accent) 50%, var(--accent-2) 50%);
  }
  .dot.free {
    background: var(--c, conic-gradient(#ff5f6d, #f2b632, #2fc98a, #22c3d6, #7c9cff, #ff6fb1, #ff5f6d));
    color: #fff;
  }
  .dot input {
    position: absolute;
    inset: 0;
    width: 100%;
    height: 100%;
    margin: 0;
    opacity: 0;
  }
  .dot:is(:has(:checked), .sel) {
    box-shadow: 0 0 0 2px var(--dialog), 0 0 0 4px var(--text);
  }
  .dot:has(:focus-visible) {
    outline: 2px solid var(--text);
    outline-offset: 5px;
  }
  .seg {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 3px;
    padding: 3px;
    border-radius: 10px;
    background: var(--fill-2);
  }
  .seg label {
    position: relative;
    display: grid;
    place-items: center;
    height: 28px;
    border-radius: 8px;
    font-size: 12px;
    color: var(--text-dim);
  }
  .seg label:hover {
    color: var(--text);
  }
  .seg label.sel {
    font-weight: 600;
    color: var(--on-accent);
    background: var(--accent);
  }
  .seg label:has(:focus-visible) {
    outline: 2px solid var(--text);
    outline-offset: 2px;
  }
  .seg input {
    position: absolute;
    inset: 0;
    margin: 0;
    opacity: 0;
  }
  footer {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 9px 10px 10px 16px;
    border-top: 1px solid var(--stroke);
    font-size: 12px;
    color: var(--text-dim);
  }
</style>
