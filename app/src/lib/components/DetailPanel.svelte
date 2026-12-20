<script lang="ts">
  import { explain } from "$lib/errors";
  import { num, tr, trn } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { bytes, eta, kindOf, percent, speed, STATE_LABEL } from "$lib/format";
  import { archiveParts, archivePick, canStartNow } from "$lib/listactions";
  import { gsap } from "$lib/motion";
  import { formatLocalTime, parseFutureLocalTime } from "$lib/schedule";
  import { selectedText, summarize } from "$lib/selection";
  import ChecksumCheck from "./ChecksumCheck.svelte";
  import FileIcon from "./FileIcon.svelte";
  import Icon from "./Icon.svelte";
  import SegmentBar from "./SegmentBar.svelte";
  import SpeedGraph from "./SpeedGraph.svelte";

  const it = $derived(dl.multi ? null : dl.selectedItem);
  const sum = $derived(dl.multi ? summarize(dl.markedItems) : null);
  const shown = $derived(!!it || !!sum);
  const wholeArchive = $derived(it ? archivePick(archiveParts(it, dl.visible).length, archiveParts(it, dl.items).length) : null);
  const live = $derived(it ? dl.live[it.id] : undefined);
  const reaction = $derived(it ? dl.reaction(it.id) : null);
  const missing = $derived(!!it && dl.files.isMissing(it));
  const moving = $derived(!!it && dl.files.isMoving(it.id));
  const marked = $derived(dl.markedItems.map((i) => i.id));
  const locked = $derived(!!it && !!dl.pending[it.id]);
  const spd = $derived(it?.state === "running" ? (live?.speed ?? 0) : 0);

  function saveSchedule(event: SubmitEvent, save: (at: number) => void) {
    event.preventDefault();
    const form = event.currentTarget as HTMLFormElement;
    const value = new FormData(form).get("scheduled-at");
    const at = typeof value === "string" ? parseFutureLocalTime(value) : null;
    if (at === null) {
      dl.toast("error", tr("Wähle einen Termin in der Zukunft."));
      return;
    }
    save(at);
  }

  let panel: HTMLElement;
  let body: HTMLElement;
  let open = false;

  // Panel gleitet herein/hinaus; beim Wechsel des Eintrags blendet der Inhalt weich über
  $effect(() => {
    const show = shown;
    if (show && !open) {
      gsap.fromTo(panel, { x: 40, opacity: 0 }, { x: 0, opacity: 1, duration: 0.5, ease: "power3.out" });
      gsap.from(body.children, { y: 10, opacity: 0, duration: 0.5, stagger: 0.04, ease: "power2.out", delay: 0.05 });
    } else if (!show && open) {
      gsap.to(panel, { x: 40, opacity: 0, duration: 0.3, ease: "power2.in" });
    }
    open = show;
  });

  let lastId: number | "multi" | null = null;
  $effect(() => {
    const id = it?.id ?? (shown ? "multi" : null);
    if (id !== null && lastId !== null && id !== lastId) {
      gsap.fromTo(body, { opacity: 0.2, y: 6 }, { opacity: 1, y: 0, duration: 0.35, ease: "power2.out" });
    }
    lastId = id;
  });
</script>

{#snippet copyable(text: string, copy: string, copied: string)}
  <dd class="copyable">
    <span class="path" title={text}>{text}</span>
    <button class="icon-btn" title={copy} aria-label={copy} onclick={() => dl.copy(text, copied)}><Icon name="copy" /></button>
  </dd>
{/snippet}

{#snippet scheduleForm(label: string, value: number | null | undefined, save: (at: number | null) => void)}
  <form class="schedule-form" onsubmit={(e) => saveSchedule(e, save)}>
    <label>
      {tr(`${label} (Ortszeit)`)}
      <input name="scheduled-at" type="datetime-local" required
        value={value != null ? formatLocalTime(value) : ""} />
    </label>
    <div class="buttons">
      {#if value != null}
        <button class="btn" type="button" onclick={() => save(null)}>{tr(`${label} entfernen`)}</button>
      {/if}
      <button class="btn" type="submit">{tr(`${label} speichern`)}</button>
    </div>
  </form>
{/snippet}

<aside bind:this={panel} class:hidden={!shown} aria-hidden={!shown}>
  <div class="body" bind:this={body}>
    {#if sum}
      {@const [picked, size] = selectedText(sum)}
      <div class="head">
        <div class="title"><div class="name">{picked}</div></div>
        <button class="icon-btn" title={tr("Auswahl aufheben (Esc)")} aria-label={tr("Auswahl aufheben")} onclick={() => (dl.selected = null)}><Icon name="close" /></button>
      </div>
      <dl class="facts num">
        <dt>{tr("Größe")}</dt><dd>{size}</dd>
        {#each sum.states as [state, n] (state)}
          <dt>{tr(STATE_LABEL[state])}</dt><dd>{n}</dd>
        {/each}
      </dl>
      <div class="buttons">
        <button class="btn" disabled={dl.bulk !== null} title={tr("Alle ausgewählten von vorn laden")} onclick={() => dl.requestReload(dl.markedItems.map((i) => i.id))}><Icon name="retry" />{tr("Neu laden")}</button>
        {#if marked.some((id) => dl.files.isMoving(id))}
          <button class="btn" onclick={() => dl.files.cancel(marked)}>{tr("Verschieben abbrechen")}</button>
        {:else if !dl.markedItems.every((i) => dl.files.isMissing(i))}
          <button class="btn" title={tr("Dateien aller ausgewählten in einen anderen Ordner verschieben")} onclick={() => dl.files.askMove(marked)}><Icon name="folder" />{tr("Verschieben nach …")}</button>
        {/if}
      </div>
    {:else if it}
      <div class="head">
        <FileIcon kind={kindOf(it.filename)} size={46} />
        <div class="title">
          <div class="name">{it.filename}</div>
          <div class="state {it.state}" aria-live="polite">{
            reaction ?? tr(missing ? "Datei nicht mehr da" : STATE_LABEL[it.state])
          }</div>
        </div>
        <button class="icon-btn" aria-label={tr("Schließen")} onclick={() => (dl.selected = null)}><Icon name="close" /></button>
      </div>

      <div class="big num">
        <span class="pct">{num(it.state === "done" ? 100 : percent(it.done, it.size), 1)}<small>%</small></span>
        <span class="spd">{speed(spd)}</span>
      </div>

      <section>
        <div class="label">{tr("Segmente")} {#if live?.connections}<span>· {trn(live.connections, "{n} Verbindung", "{n} Verbindungen")}</span>{/if}</div>
        <SegmentBar segments={live?.segments ?? []} total={it.size} done={it.state === "done"} />
      </section>

      <section>
        <div class="label">{tr("Geschwindigkeit")} <span>{tr("· letzte 60 s")}</span></div>
        <div class="graph"><SpeedGraph data={live?.history ?? []} height={72} /></div>
      </section>

      <dl class="facts num">
        <dt>{tr("Geladen")}</dt><dd>{tr("{done} von {size}", { done: bytes(it.done), size: bytes(it.size) })}</dd>
        {#if it.state === "running" && it.size}<dt>{tr("Restzeit")}</dt><dd>{eta(it.size - it.done, spd) || "–"}</dd>{/if}
        <dt>{tr("Fortsetzen")}</dt><dd>{tr(it.resumable ? "Ja, Server unterstützt Teilbereiche" : "Nein, Server liefert nur am Stück")}</dd>
        <dt>{tr("Ziel")}</dt>{@render copyable(it.path, tr("Pfad kopieren"), tr("Pfad kopiert"))}
        <dt>{tr("Adresse")}</dt>{@render copyable(it.url, tr("Link kopieren"), tr("Link kopiert"))}
        {#if it.error}<dt>{tr("Fehler")}</dt><dd class="err">{explain(it.error)}</dd>{/if}
      </dl>

      {#key it.id}
        {@const id = it.id}
        {#if it.state !== "running" && it.state !== "done"}
          {@render scheduleForm("Starttermin", it.scheduled_at, (at) => { void dl.schedule(id, at); })}
        {/if}
        {#if it.state === "queued" || it.state === "running"}
          {@render scheduleForm("Pausentermin", it.pause_at, (at) => { void dl.schedulePause(id, at); })}
        {/if}
        {#if it.state === "done"}<ChecksumCheck {id} />{/if}
      {/key}

      <div class="buttons">
        {#if it.state === "running" || it.state === "queued"}
          {#if canStartNow(it) && !dl.starting[it.id]}
            <button class="btn primary" disabled={locked} onclick={() => dl.startNow(it.id)}><Icon name="play" />{tr("Jetzt starten")}</button>
          {/if}
          <button class="btn" disabled={locked} onclick={() => dl.pause(it.id)}><Icon name="pause" />{tr("Pausieren")}</button>
        {:else if it.state !== "done"}
          <button class="btn primary" disabled={locked} onclick={() => dl.resume(it.id)}><Icon name={it.state === "failed" ? "retry" : "play"} />{tr(it.state === "failed" ? "Erneut" : "Fortsetzen")}</button>
        {:else if !missing}
          <button class="btn primary" onclick={() => dl.openFile(it.id)}><Icon name="open" />{tr("Öffnen")}</button>
        {/if}
        <button class="btn" class:primary={missing} disabled={locked} title={tr("Datei von vorn laden, eine fertige bleibt bis dahin liegen")} onclick={() => dl.requestReload([it.id])}><Icon name="retry" />{tr("Neu laden")}</button>
        {#if dl.canExtract(it) && !missing}
          <button class="btn" onclick={() => dl.offerArchive(it)}>{tr("Entpacken")}</button>
          <button class="btn" title={tr("Sucht beschädigte und fehlende Teile, ohne zu entpacken")} onclick={() => dl.offerArchive(it, true)}>{tr("Archiv prüfen")}</button>
        {/if}
        {#if wholeArchive}
          <button class="btn" onclick={() => dl.selectArchive(it)}>{wholeArchive}</button>
        {/if}
        {#if moving}
          <button class="btn" onclick={() => dl.files.cancel([it.id])}>{tr("Verschieben abbrechen")}</button>
        {:else if !missing}
          <button class="btn" onclick={() => dl.files.askMove([it.id])}>{tr("Verschieben nach …")}</button>
          <button class="btn" title={tr("Umbenennen (F2)")} onclick={() => dl.files.askRename(it.id)}>{tr("Umbenennen …")}</button>
        {/if}
        <button class="btn" onclick={() => dl.showInFolder(it.id)}><Icon name="folder" />{tr("Ordner")}</button>
        <button class="btn danger" title={tr("Eintrag und Datei löschen (Umschalt+Entf)")} onclick={() => dl.requestRemoval([it.id], { files: true })}><Icon name="trash" />{tr("Löschen …")}</button>
      </div>
    {/if}
  </div>
</aside>

<style>
  .schedule-form, .schedule-form label { display: grid; gap: 8px; }
  .schedule-form input {
    color: var(--text);
    border: 1px solid var(--stroke-2);
    border-radius: 6px;
    background: var(--fill-2);
    padding: 4px 8px;
  }
  aside {
    width: 340px;
    flex-shrink: 0;
    margin: 0 12px 12px 0;
    border-radius: var(--radius-lg);
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    overflow: hidden auto;
  }
  aside.hidden {
    width: 0;
    margin: 0;
    box-shadow: none;
    pointer-events: none;
  }
  .body {
    padding: 16px;
    display: flex;
    flex-direction: column;
    gap: 18px;
    min-width: 330px; /* 10 px für die Bildlaufleiste */
  }
  @media (max-width: 1100px) {
    aside {
      width: 300px;
    }
    .body {
      min-width: 290px;
    }
  }
  .head {
    display: flex;
    gap: 12px;
    align-items: center;
  }
  .title {
    flex: 1;
    min-width: 0;
  }
  .name {
    font-weight: 600;
    font-size: 14.5px;
    overflow-wrap: anywhere;
    line-height: 1.3;
  }
  .state {
    font-size: 12px;
    margin-top: 3px;
    color: var(--text-dim);
  }
  .state.running {
    color: var(--accent);
  }
  .state.done {
    color: var(--ok);
  }
  .state.failed {
    color: var(--bad);
  }
  .big {
    display: flex;
    align-items: baseline;
    justify-content: space-between;
  }
  .pct {
    font-size: 40px;
    font-weight: 700;
    letter-spacing: -0.02em;
    background: linear-gradient(120deg, #fff, #c8d2ff);
    -webkit-background-clip: text;
    background-clip: text;
    color: transparent;
  }
  .pct small {
    font-size: 20px;
    margin-left: 2px;
  }
  .spd {
    font-size: 15px;
    font-weight: 600;
    color: var(--accent);
  }
  .label {
    font-size: 11.5px;
    letter-spacing: 0.04em;
    text-transform: uppercase;
    color: var(--text-faint);
    margin-bottom: 8px;
  }
  .label span {
    text-transform: none;
    letter-spacing: 0;
  }
  .graph {
    border-radius: 8px;
    overflow: hidden;
    background: rgba(255, 255, 255, 0.025);
    box-shadow: inset 0 0 0 1px var(--stroke);
  }
  .facts {
    display: grid;
    grid-template-columns: 82px 1fr;
    gap: 7px 10px;
    margin: 0;
    font-size: 12.5px;
  }
  dt {
    color: var(--text-faint);
  }
  dd {
    margin: 0;
    color: var(--text-dim);
    min-width: 0;
  }
  .copyable {
    display: flex;
    align-items: center;
    gap: 4px;
  }
  .copyable .icon-btn {
    flex: none;
    width: 22px;
    height: 22px;
    margin: -3px 0;
  }
  .copyable .icon-btn :global(svg) {
    width: 14px;
    height: 14px;
  }
  .path {
    flex: 1;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    user-select: text;
  }
  .err {
    color: var(--bad);
  }
  .buttons {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
  }
  .btn.danger:hover:not(:disabled) {
    color: var(--bad);
  }
</style>
