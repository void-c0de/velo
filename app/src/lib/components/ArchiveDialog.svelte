<script lang="ts">
  import { explain, report } from "$lib/errors";
  import { tr, trn } from "$lib/i18n.svelte";
  import { tick, untrack } from "svelte";
  import { Channel, invoke } from "@tauri-apps/api/core";
  import { CANCELLED, hasNew, lookedAt, NO_FINDINGS, partStates, problemText, reloadable, tested } from "$lib/archive";
  import { dl } from "$lib/downloads.svelte";
  import { grabber } from "$lib/linkgrabber.svelte";
  import type { ArchiveTest, PartProblem } from "$lib/types";
  import Icon from "./Icon.svelte";

  let dialog = $state<HTMLDialogElement>();
  let password = $state("");
  let error = $state("");
  /** 7-Zip prüft gerade */
  let testing = $state(false);
  /** „Entpacken“ ist geklickt, Velo sieht noch nach den Teilen */
  let sending = $state(false);
  let percent = $state(0);
  let stopping = $state(false);
  let found = $state.raw(NO_FINDINGS);
  const { parts, problems, result } = $derived(found);
  /** abgewählt: nicht neu laden */
  let skipped = $state<string[]>([]);
  let saved = $state<string[]>([]);
  let listOpen = $state(false);
  let remember = $state(false);
  let show = $state(false);
  const item = $derived(dl.archiveOffers[0]);
  const active = $derived(!!item && !grabber.open && !dl.settingsOpen);
  const busy = $derived(testing || sending);
  /** Warum die Warteschlange nicht weiterkam */
  const reason = $derived.by(() => {
    const entry = item && dl.items.find((i) => i.id === item.id);
    const waits = entry && dl.archiveJob(entry);
    if (waits?.status === "password") return waits.error ? explain(waits.error) : tr("Kein gemerktes Passwort passt.");
    return waits?.status === "problem" && waits.error ? explain(waits.error) : "";
  });
  const clean = $derived(!!result && !result.problems.length && !result.damaged.length && !result.doubt);
  const chosen = $derived(problems.filter((p) => reloadable(p) && !skipped.includes(p.name)));

  $effect(() => {
    if (active && dialog && !dialog.open) dialog.showModal();
    else if (!active && dialog?.open && !busy) dialog.close();
  });

  /** Archiv, zu dem die Befunde gehören, und der Stand seiner Teile */
  let shown: number | undefined;
  let shownStates = "";
  const states = $derived(active ? partStates(item.id, dl.items) : "");

  // Bei jedem Archiv frisch laden. Verdeckt nur ein anderes Fenster den Dialog, bleiben die Befunde.
  $effect(() => {
    if (!item) shown = undefined;
    if (!active || !item.id) return;
    const { id, test } = item;
    untrack(() => {
      void loadSaved();
      if (shown === id) return;
      shown = id;
      shownStates = states;
      error = "";
      reset();
      skipped = [];
      found = NO_FINDINGS;
      if (test) void check();
      else void lookAtParts(id);
    });
  });

  // Wird ein Teil fertig, während der Dialog offen ist, stimmt die Liste nicht mehr
  $effect(() => {
    if (!active || busy || states === shownStates) return;
    shownStates = states;
    const { id } = item;
    untrack(() => void lookAtParts(id));
  });

  /** Fehlt ein Teil oder passt er nicht? Liefert, ob etwas Neues dazukam. */
  async function lookAtParts(id: number): Promise<boolean> {
    try {
      const now = await invoke<{ parts: number; problems: PartProblem[] }>("check_archive_parts", { id });
      if (item?.id !== id) return false;
      const seen = problems;
      found = lookedAt(found, now.parts, now.problems);
      return hasNew(seen, problems);
    } catch (e) {
      if (item?.id === id) error = report(e);
      return false;
    }
  }

  /** Lässt 7-Zip prüfen. `null`: abgebrochen oder gescheitert, dann steht der Grund in `error`. */
  async function runTest(id: number): Promise<ArchiveTest | null> {
    const onProgress = new Channel<number>();
    onProgress.onmessage = (p) => (percent = p);
    listOpen = false;
    percent = 0;
    stopping = false;
    error = "";
    testing = true;
    void tick().then(() => dialog?.querySelector<HTMLElement>("#archive-cancel")?.focus());
    try {
      return await invoke<ArchiveTest>("test_archive", { id, password: password || null, onProgress });
    } catch (e) {
      if (String(e) !== CANCELLED) error = report(e);
      return null;
    } finally {
      testing = false;
    }
  }

  function cancel() {
    stopping = true;
    void invoke("cancel_archive");
  }

  async function focusPassword() {
    await tick();
    dialog?.querySelector<HTMLInputElement>("#archive-password")?.focus();
  }

  async function check() {
    if (busy || !item) return;
    const { id } = item;
    found = { ...found, result: null };
    const done = await runTest(id);
    if (done) {
      found = tested(done);
      skipped = [];
    } else {
      await lookAtParts(id);
    }
    await focusPassword();
  }

  async function reload() {
    if (busy || !item) return;
    const list = chosen;
    reset();
    dl.dismissArchive(item.id);
    await dl.reloadParts(list);
  }

  async function loadSaved() {
    try {
      saved = await invoke<string[]>("archive_passwords");
    } catch {
      saved = []; // Entpacken geht auch ohne gemerkte Passwörter
    }
  }

  function reset() {
    password = "";
    remember = false;
    show = false;
    listOpen = false;
  }

  function pick(p: string) {
    password = p;
    listOpen = false;
    dialog?.querySelector<HTMLInputElement>("#archive-password")?.focus();
  }

  async function forget(p: string) {
    try {
      await invoke("forget_archive_password", { password: p });
      saved = saved.filter((x) => x !== p);
      if (saved.length === 0) listOpen = false;
    } catch (e) {
      error = report(e);
    }
  }

  /** Schließt nur das Fenster, die Zeile über der Liste bleibt. */
  function close() {
    if (busy || !item) return;
    reset();
    dl.dismissArchive(item.id);
  }

  async function extract(event: SubmitEvent) {
    event.preventDefault();
    if (busy || !item) return;
    const { id } = item;
    // Was der Knopf beim Klick sagte: „Trotzdem entpacken“, oder 7-Zip fand keinen Fehler
    const force = problems.length > 0 || clean;
    sending = true;
    try {
      // Seit dem Öffnen kann ein Teil verschwunden sein
      if (!clean && (await lookAtParts(id))) return;
      if (item?.id !== id) return;
      error = "";
      await invoke("extract_archive", { id, password: password || null, remember, force });
      // Ab hier zeigt die Zeile über der Liste, wie es weitergeht
      reset();
      dl.dismissArchive(id);
    } catch (e) {
      error = report(e);
    } finally {
      sending = false;
    }
    await focusPassword();
  }
</script>

<dialog
  bind:this={dialog}
  aria-labelledby="archive-title"
  oncancel={(event) => {
    event.preventDefault();
    // Esc schließt zuerst nur die Liste
    if (listOpen) listOpen = false;
    else close();
  }}
>
  {#if item}
    {#key item.id}
      <form onsubmit={extract}>
        <h2 id="archive-title">{tr("Archiv entpacken?")}</h2>
        <p class="filename">{item.filename}</p>
        {#if reason && !error && !result && !testing}<p class="reason" role="status">{reason}</p>{/if}
        <p>{tr("Velo legt die Dateien neben dem Archiv in einem eigenen Ordner ab.")}</p>
        <label for="archive-password">{tr("Passwort (optional)")}</label>
        <div class="field">
          <input id="archive-password" type={show ? "text" : "password"} maxlength="4096" bind:value={password} disabled={busy} autocomplete="off" spellcheck="false" />
          <button type="button" class="side" disabled={busy || !password} aria-pressed={show} onclick={() => (show = !show)}>{tr(show ? "Verbergen" : "Anzeigen")}</button>
          {#if saved.length}
            <button type="button" class="side" disabled={busy} aria-expanded={listOpen} aria-controls="saved-passwords" onclick={() => (listOpen = !listOpen)}>
              {tr("Gemerkte")} <span class="chev" class:open={listOpen}>›</span>
            </button>
          {/if}
        </div>
        {#if listOpen}
          <ul id="saved-passwords" aria-label={tr("Gemerkte Passwörter")}>
            {#each saved as p (p)}
              <li>
                <button type="button" class="pick" title={p} onclick={() => pick(p)}>{p}</button>
                <button type="button" class="del" aria-label={tr("Passwort vergessen")} title={tr("Vergessen")} onclick={() => forget(p)}><Icon name="close" size={12} /></button>
              </li>
            {/each}
          </ul>
        {/if}
        {#if password && !saved.includes(password)}
          <label class="keep"><input type="checkbox" bind:checked={remember} disabled={busy} /> {tr("Passwort merken")}</label>
        {/if}
        {#if error}<p class="error" role="alert">{error}</p>{/if}
        {#if clean && result && !testing}
          <p class="ok" role="status">{trn(result.files, "Archiv ist in Ordnung, {n} Datei geprüft.", "Archiv ist in Ordnung, {n} Dateien geprüft.")}</p>
        {/if}
        {#if problems.length && !testing}
          <section class="findings" aria-labelledby="archive-findings" role="status">
            <strong id="archive-findings">
              {result?.doubt
                ? tr("Das Passwort ist falsch oder das Archiv ist beschädigt")
                : parts > 1 ? trn(problems.length, "{n} Teil ist nicht in Ordnung", "{n} Teile sind nicht in Ordnung") : tr("Das Archiv ist nicht in Ordnung")}
            </strong>
            <ul class="parts">
              {#each problems as p (p.name)}
                <li>
                  <label>
                    {#if reloadable(p)}
                      <input type="checkbox" checked={!skipped.includes(p.name)} onchange={() => (skipped = skipped.includes(p.name) ? skipped.filter((n) => n !== p.name) : [...skipped, p.name])} />
                    {/if}
                    <span class="part">{p.name}</span>
                    <span class="why">{problemText(p)}</span>
                  </label>
                </li>
              {/each}
            </ul>
            {#if problems.some((p) => p.id === null && p.kind === "missing")}
              <p class="hint">{tr("Fehlendes, das nicht in der Liste steht, musst du selbst hinzufügen.")}</p>
            {/if}
            {#if problems.some(reloadable)}
              <button class="btn" class:primary={!result?.doubt} type="button" disabled={sending || !chosen.length} onclick={reload}>
                <Icon name="retry" />{parts > 1 ? trn(chosen.length, "{n} Teil neu laden", "{n} Teile neu laden") : tr("Archiv neu laden")}
              </button>
            {/if}
          </section>
        {/if}
        {#if result?.damaged.length && !testing}
          <div class="findings" role="status">
            <strong>{tr("Beschädigte Dateien im Archiv:")}</strong>
            <ul class="parts">
              {#each result.damaged.slice(0, 5) as name (name)}<li class="part">{name}</li>{/each}
            </ul>
            {#if result.damaged.length > 5}<p class="hint">{tr("und {n} weitere", { n: result.damaged.length - 5 })}</p>{/if}
          </div>
        {/if}
        {#if testing}
          {@const label = tr(stopping ? "Wird abgebrochen …" : "Wird geprüft …")}
          <div class="run">
            <span class="num">{label} {percent} %</span>
            <div class="bar" role="progressbar" aria-label={label} aria-valuemin="0" aria-valuemax="100" aria-valuenow={percent}>
              <span style:transform="scaleX({percent / 100})"></span>
            </div>
          </div>
        {/if}
        <footer>
          {#if testing}
            <button class="btn" id="archive-cancel" type="button" onclick={cancel}>{tr("Abbrechen")}</button>
          {:else}
            <button class="btn" type="button" disabled={sending} onclick={close}>{tr("Schließen")}</button>
            <button class="btn" type="button" title={tr("Sucht beschädigte und fehlende Teile, ohne zu entpacken")} disabled={sending} onclick={check}>{tr("Prüfen")}</button>
            <button class="btn" class:primary={result?.doubt || !problems.some(reloadable)} disabled={sending} type="submit">{tr(problems.length ? "Trotzdem entpacken" : "Entpacken")}</button>
          {/if}
        </footer>
      </form>
    {/key}
  {/if}
</dialog>

<style>
  dialog {
    width: min(440px, calc(100vw - 32px));
    padding: 24px;
    color: var(--text);
    background: #1e1f2c;
    border: 1px solid var(--stroke-2);
    border-radius: var(--radius-lg);
  }
  dialog::backdrop { background: rgb(0 0 0 / 55%); }
  form { display: grid; gap: 8px; }
  h2, p { margin: 0; }
  .filename { overflow-wrap: anywhere; font-weight: 600; }
  label { margin-top: 12px; }
  .field { display: flex; gap: 6px; }
  .side {
    flex: none;
    padding: 0 10px;
    white-space: nowrap;
    font-size: 12.5px;
    color: var(--text-dim);
    background: var(--fill-2);
    border-radius: var(--radius);
  }
  .side:hover:not(:disabled) { color: var(--text); }
  .side:disabled { opacity: 0.5; }
  .chev { display: inline-block; transition: transform 0.2s; transform: rotate(90deg); }
  .chev.open { transform: rotate(-90deg); }
  ul {
    margin: 0;
    padding: 4px;
    max-height: 168px;
    overflow-y: auto;
    list-style: none;
    background: var(--fill-2);
    border: 1px solid var(--stroke-2);
    border-radius: var(--radius);
  }
  li { display: flex; align-items: center; border-radius: 6px; }
  li:hover, li:focus-within { background: var(--accent-soft); }
  .pick {
    flex: 1;
    min-width: 0;
    padding: 7px 8px;
    text-align: left;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    color: var(--text);
  }
  .del { flex: none; padding: 7px 9px; color: var(--text-faint); }
  .del:hover { color: var(--bad); }
  .keep { display: flex; align-items: center; gap: 8px; margin-top: 2px; }
  .keep input { accent-color: var(--accent); }
  .field input {
    flex: 1;
    min-width: 0;
    padding: 8px 10px;
    color: inherit;
    background: var(--fill-2);
    border: 1px solid var(--stroke-2);
    border-radius: var(--radius);
  }
  .error { color: var(--bad); overflow-wrap: anywhere; }
  .reason { color: var(--warn); overflow-wrap: anywhere; }
  .ok { color: var(--ok); }
  .findings { display: grid; justify-items: start; gap: 8px; margin-top: 8px; font-size: 13px; }
  .findings strong { color: var(--warn); }
  .parts { width: 100%; }
  .parts li { padding: 4px 8px; }
  .parts li label { display: flex; align-items: center; gap: 8px; width: 100%; margin: 0; }
  .parts input { flex: none; accent-color: var(--accent); }
  .part { flex: 1; min-width: 0; overflow-wrap: anywhere; }
  .why, .hint { color: var(--text-dim); font-size: 12.5px; }
  .run { display: grid; gap: 8px; margin-top: 12px; color: var(--text-dim); }
  .bar { height: 6px; overflow: hidden; border-radius: 6px; background: var(--fill-3); }
  .bar span {
    display: block;
    height: 100%;
    background: linear-gradient(90deg, var(--accent), var(--accent-2));
    transform-origin: left;
    transition: transform 200ms var(--ease);
  }
  @media (prefers-reduced-motion: reduce) { .bar span { transition: none; } }
  footer { display: flex; justify-content: flex-end; gap: 8px; margin-top: 12px; }
</style>
