<script lang="ts">
  import { explain } from "$lib/errors";
  import { tr, trn } from "$lib/i18n.svelte";
  import { tick } from "svelte";
  import { dl } from "$lib/downloads.svelte";
  import { modal, nativeDialogOpen } from "$lib/focus";
  import { bytes, kindOf } from "$lib/format";
  import { grabber, viaBrowser, type Row } from "$lib/linkgrabber.svelte";
  import { gsap } from "$lib/motion";
  import { describeBatch } from "$lib/notices";
  import { parseFutureLocalTime } from "$lib/schedule";
  import type { Existing, LinkKind } from "$lib/types";
  import FileIcon from "./FileIcon.svelte";
  import Icon from "./Icon.svelte";

  let backdrop = $state<HTMLElement>();
  let card = $state<HTMLElement>();
  let list = $state<HTMLElement>();
  let visible = $state(false);
  let editing = $state<string | null>(null);

  const KIND: Record<LinkKind, { l: string; one: string; icon: string }> = {
    direct: { l: "Dateien", one: "Datei", icon: "down" },
    video: { l: "Videos", one: "Video", icon: "video" },
    torrent: { l: "Torrents", one: "Torrent", icon: "archive" },
    magnet: { l: "Magnets", one: "Magnet", icon: "link" },
    hoster: { l: "Filehoster", one: "Hoster", icon: "folder" },
    page: { l: "Webseiten", one: "Seite", icon: "document" },
  };

  /** Auswahl „Anderer Ordner …“, kein gültiger Pfad */
  const OTHER = "?";

  const EXISTING: { v: Existing; l: string }[] = [
    { v: "skip", l: "Überspringen" },
    { v: "rename", l: "Umbenennen" },
    { v: "replace", l: "Ersetzen" },
  ];

  $effect(() => {
    if (grabber.open && !visible) {
      visible = true;
      tick().then(() => {
        if (!backdrop || !card) return;
        gsap.fromTo(backdrop, { opacity: 0 }, { opacity: 1, duration: 0.25 });
        gsap.fromTo(card, { opacity: 0, y: 24, scale: 0.96 }, { opacity: 1, y: 0, scale: 1, duration: 0.55, ease: "power3.out" });
        gsap.from(card.querySelectorAll(".lrow, .phead"), {
          opacity: 0,
          x: -12,
          duration: 0.4,
          stagger: { each: 0.025, amount: 0.5 },
          delay: 0.1,
          ease: "power2.out",
          clearProps: "transform,opacity",
        });
      });
    } else if (!grabber.open && visible) {
      if (!backdrop || !card) {
        visible = false;
        return;
      }
      gsap.to(backdrop, { opacity: 0, duration: 0.3 });
      gsap.to(card, { opacity: 0, y: 12, scale: 0.97, duration: 0.25, ease: "power2.in", onComplete: () => (visible = false) });
    }
  });

  // Hinzugefügtes erscheint gleich in der Liste, auch wenn der Dialog schon zu ist
  $effect(() => {
    if (!grabber.adding) return;
    const timer = setInterval(() => void dl.refresh(), 1500);
    return () => clearInterval(timer);
  });

  /** Statuspunkt springt beim Ergebnis kurz auf */
  function popOnCheck(node: HTMLElement, done: boolean) {
    return {
      update(d: boolean) {
        if (d && !done) gsap.fromTo(node, { scale: 0.2 }, { scale: 1, duration: 0.5, ease: "back.out(3)" });
        done = d;
      },
    };
  }

  async function add() {
    if (grabber.adding) return;
    const scheduledAt = grabber.planStart ? parseFutureLocalTime(grabber.startLocal) : null;
    if (grabber.planStart && scheduledAt === null) {
      dl.toast("error", tr("Wähle einen Starttermin in der Zukunft."));
      return;
    }
    const { pkgs, dir } = grabber;
    const sum = await grabber.addSelected(scheduledAt);
    const notice = describeBatch(sum, dir !== null);
    if (notice) dl.toast(notice.kind, notice.text);
    if (sum.new + sum.resumed + sum.already + sum.browser === 0) return;
    // Inzwischen geschlossen oder eine neue Sammlung gezeigt? Dann bleibt der Dialog, wie er ist
    if (card && grabber.open && grabber.pkgs === pkgs) {
      // Karte "fliegt" in die Liste
      await gsap.to(card, { scale: 0.5, y: -160, x: -120, opacity: 0, duration: 0.45, ease: "power3.in" });
      grabber.close();
    }
    await dl.reload();
  }

  function pickDir(to: string) {
    if (to !== OTHER) void grabber.setDir(to || null);
    else grabber.chooseDir().catch((e) => dl.toast("error", explain(e)));
  }

  const rowKind = (r: Row): LinkKind => grabber.kindOf(r);

  function pkgSize(rows: Row[]) {
    const s = rows.reduce((a, r) => a + (r.check?.size ?? 0), 0);
    return s ? bytes(s) : "";
  }

  const allVisibleSelected = $derived(grabber.pkgs.flatMap((p) => grabber.visible(p)).every((r) => r.selected));
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && grabber.open && !editing && !nativeDialogOpen() && grabber.close()} />

{#if visible}
  <div class="backdrop" bind:this={backdrop} onclick={() => grabber.close()} role="presentation"></div>
  <div class="card" bind:this={card} use:modal role="dialog" aria-modal="true" aria-label={tr("LinkGrabber")}>
    <header>
      <div class="title">
        <h2>
          {#if grabber.shown === 0 && grabber.checking > 0}
            {tr("Suche Downloads …")}
          {:else if grabber.hidesPages}
            {trn(grabber.shown, "{n} Download gefunden", "{n} Downloads gefunden")}
          {:else}
            {trn(grabber.shown, "{n} Link gefunden", "{n} Links gefunden")}
          {/if}
        </h2>
        <span class="sub">
          {#if grabber.checking > 0}
            <span class="spin"></span> {tr("prüfe {n} …", { n: grabber.checking })}
          {:else}
            {tr("alle geprüft")}
          {/if}
        </span>
      </div>
      <button class="icon-btn" aria-label={tr("Schließen")} onclick={() => grabber.close()}><Icon name="close" /></button>
    </header>

    <div class="chips">
      <button class:sel={grabber.kindFilter === null} onclick={() => (grabber.kindFilter = null)}>{tr("Alle")} <b>{grabber.shown}</b></button>
      {#each Object.entries(grabber.kinds) as [k, n] (k)}
        <button class:sel={grabber.kindFilter === k} onclick={() => (grabber.kindFilter = k as LinkKind)}>
          <Icon name={KIND[k as LinkKind].icon} size={13} />{tr(KIND[k as LinkKind].l)} <b>{n}</b>
        </button>
      {/each}
      {#if grabber.hiddenPages > 0}
        <button class="all" onclick={() => (grabber.showPages = true)}>{trn(grabber.hiddenPages, "{n} Webseite einblenden", "{n} Webseiten einblenden")}</button>
      {:else if grabber.showPages}
        <button class="all" onclick={() => { grabber.showPages = false; grabber.kindFilter = null; }}>{tr("Webseiten ausblenden")}</button>
      {/if}
      <span class="grow"></span>
      {#if grabber.failedRows.length}
        <button class="all" title={tr("Alle fehlgeschlagenen Links erneut prüfen")} onclick={() => grabber.recheck(grabber.failedRows)}><Icon name="retry" size={13} />{tr("Erneut prüfen")} <b>{grabber.failedRows.length}</b></button>
      {/if}
      <button class="all" onclick={() => grabber.toggleAll(!allVisibleSelected)}>{tr(allVisibleSelected ? "Keine auswählen" : "Alle auswählen")}</button>
    </div>

    <div class="list" bind:this={list}>
      {#each grabber.pkgs as p (p)}
        {@const rows = grabber.visible(p)}
        {#if rows.length}
          {#if p.rows.length > 1}
            <button class="phead" onclick={() => (p.open = !p.open)}>
              <span class="chev" class:open={p.open}>›</span>
              <Icon name="archive" size={14} />
              <span class="pname">{p.name}</span>
              <span class="pmeta num">{tr("{n} Teile", { n: p.rows.length })} {pkgSize(p.rows) ? `· ${pkgSize(p.rows)}` : ""}</span>
            </button>
          {/if}
          {#if p.open || p.rows.length === 1}
            {#each rows as r (r)}
              {@const k = rowKind(r)}
              {@const failed = grabber.failed(r)}
              {@const choice = grabber.choice(r)}
              <div class="lrow" class:off={failed && !r.selected} class:nested={p.rows.length > 1}>
                <input
                  type="checkbox"
                  bind:checked={() => r.selected, (on) => grabber.select(r, on)}
                  title={failed ? tr("Trotzdem versuchen") : undefined}
                  aria-label={tr(failed ? "Trotzdem versuchen" : "Auswählen")}
                />
                <FileIcon kind={k === "video" ? "video" : k === "page" ? "document" : kindOf(grabber.name(r))} size={30} />
                <div class="main">
                  {#if editing === r.link.url}
                    <!-- svelte-ignore a11y_autofocus -->
                    <input
                      class="rename"
                      value={grabber.name(r)}
                      autofocus
                      onblur={(e) => {
                        grabber.rename(r, e.currentTarget.value);
                        editing = null;
                      }}
                      onkeydown={(e) => {
                        if (e.key === "Enter") e.currentTarget.blur();
                        if (e.key === "Escape") {
                          // Alten Namen behalten und nicht gleich den ganzen Dialog schließen
                          e.stopPropagation();
                          e.currentTarget.value = grabber.name(r);
                          editing = null;
                        }
                      }}
                    />
                  {:else}
                    <button class="fname" title={tr("{name} (Doppelklick oder F2 zum Umbenennen)", { name: grabber.name(r) })} ondblclick={() => (editing = r.link.url)} onkeydown={(e) => e.key === "F2" && (editing = r.link.url)} onclick={() => grabber.select(r, !r.selected)}>
                      {grabber.name(r)}{#if r.rename}<span class="edited"> · {tr("umbenannt")}</span>{/if}
                    </button>
                  {/if}
                  <div class="url" title={r.link.url}>
                    {r.link.host || r.link.url}{#if choice}&nbsp;· <span class="there">{tr("schon vorhanden ({size})", { size: bytes(r.exists) })}</span>{/if}
                  </div>
                </div>
                <div class="marks">
                  {#if choice}
                    <select
                      value={choice}
                      onchange={(e) => (r.existing = e.currentTarget.value as Existing)}
                      aria-label={tr("{name} ist schon vorhanden", { name: grabber.name(r) })}
                    >
                      {#if choice === "auto"}<option value="auto">{tr("Automatisch")}</option>{/if}
                      {#each EXISTING as o}<option value={o.v}>{tr(o.l)}</option>{/each}
                    </select>
                  {/if}
                  <span class="tag {k}">{tr(KIND[k].one)}</span>
                </div>
                <span class="size num">{r.check?.size ? bytes(r.check.size) : ""}</span>
                <span class="state" title={r.check?.message ? explain(r.check.message) : ""}>
                  {#if !r.check}
                    <span class="spin"></span>
                  {:else}
                    <span class="dot {viaBrowser(r.check) ? "browser" : r.check.status}" use:popOnCheck={!!r.check}></span>
                    <span class="stext">{tr({ online: "online", offline: "offline", limited: "limitiert", captcha: "Browser", browser: "Browser", unsupported: r.check.message?.endsWith("folgt") ? "folgt" : "keine Datei" }[r.check.status])}</span>
                    {#if failed}
                      <button class="icon-btn" title={tr("Erneut prüfen")} aria-label={tr("{name} erneut prüfen", { name: grabber.name(r) })} onclick={() => grabber.recheck([r])}><Icon name="retry" size={13} /></button>
                    {/if}
                  {/if}
                </span>
              </div>
            {/each}
          {/if}
        {/if}
      {/each}
    </div>

    <div class="schedule-options">
      <label class="toggle dir">
        {tr("Speichern in:")}
        <select
          value={grabber.dir ?? ""}
          title={grabber.dir ?? dl.settings?.download_dir}
          disabled={grabber.adding}
          onchange={(e) => {
            const to = e.currentTarget.value;
            // Bis ein Ordner gewählt ist, gilt der alte
            e.currentTarget.value = grabber.dir ?? "";
            pickDir(to);
          }}
        >
          <option value="">{dl.settings?.download_dir ?? ""}</option>
          {#each grabber.folders.filter((d) => d !== dl.settings?.download_dir) as d (d)}<option value={d}>{d}</option>{/each}
          <option value={OTHER}>{tr("Anderer Ordner …")}</option>
        </select>
      </label>
      {#if grabber.lacking}
        <span class="space lacking num" role="status">{tr("Es fehlen {size}", { size: bytes(grabber.lacking) })}</span>
      {:else if grabber.space?.free != null}
        <span class="space num">{tr("{size} frei", { size: bytes(grabber.space.free) })}</span>
      {/if}
      <label class="toggle">
        <input type="checkbox" bind:checked={grabber.planStart} />
        {tr("Später starten")}
      </label>
      {#if grabber.planStart}
        <label class="toggle start-time">
          {tr("Start (Ortszeit)")}
          <input type="datetime-local" bind:value={grabber.startLocal} />
        </label>
      {/if}
      {#if grabber.conflicts}
        <label class="toggle existing">
          {trn(grabber.conflicts, "{n} Datei gibt es schon:", "{n} Dateien gibt es schon:")}
          <select
            value={grabber.existing}
            onchange={(e) => grabber.setExisting(e.currentTarget.value as Existing | "auto")}
            title={tr("Automatisch: Gleiche Größe wird übersprungen, Angefangenes fortgesetzt, alles andere umbenannt. Haben mehrere Links denselben Namen, ersetzt nur der erste die alte Datei.")}
          >
            <option value="auto">{tr("Automatisch")}</option>
            {#each EXISTING as o}<option value={o.v}>{tr(o.l)}</option>{/each}
          </select>
        </label>
      {/if}
    </div>

    <footer>
      <label class="toggle">
        <input type="checkbox" bind:checked={() => grabber.folderPerPackage, (on) => grabber.setFolderPerPackage(on)} />
        {tr("Ordner pro Paket")}
      </label>
      <span class="grow"></span>
      <span class="sum num">
        {tr("{n} ausgewählt", { n: grabber.selectedRows.length })}{grabber.selectedSize ? ` · ${bytes(grabber.selectedSize)}` : ""}
      </span>
      <button class="btn" onclick={() => grabber.close()}>{tr("Abbrechen")}</button>
      <button class="btn primary" disabled={grabber.selectedRows.length === 0 || grabber.adding || (grabber.planStart && !grabber.startLocal)} onclick={add}>
        <Icon name="down" />{grabber.adding ? tr("Füge hinzu … {n}", { n: grabber.addDone }) : tr(grabber.planStart ? "Start planen" : "Laden")}
      </button>
    </footer>
  </div>
{/if}

<style>
  .schedule-options {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 12px;
    padding: 8px 18px;
  }
  .dir select {
    max-width: 260px;
    text-overflow: ellipsis;
  }
  .space {
    font-size: 12px;
    color: var(--text-dim);
  }
  .space.lacking {
    color: var(--warn);
  }
  .start-time input {
    color: var(--text);
    background: var(--fill-2);
    border: 1px solid var(--stroke-2);
    border-radius: 6px;
    padding: 3px 6px;
  }
  select {
    height: 26px;
    padding: 0 6px;
    border: 1px solid var(--stroke-2);
    border-radius: 6px;
    font: inherit;
    font-size: 12px;
    color: var(--text);
    background: var(--fill-2);
  }
  option {
    background: var(--dialog);
  }
  .existing {
    margin-left: auto;
  }
  .marks {
    display: flex;
    align-items: center;
    gap: 8px;
  }
  .there {
    color: var(--warn);
  }
  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 40;
    background: var(--scrim);
  }
  .card {
    position: fixed;
    z-index: 41;
    left: 50%;
    top: 50%;
    translate: -50% -50%;
    width: min(860px, calc(100vw - 40px));
    height: min(620px, calc(100vh - 70px));
    display: flex;
    flex-direction: column;
    border-radius: 18px;
    background: var(--pop-2);
    box-shadow: 0 24px 70px color-mix(in srgb, var(--shade) 50%, transparent), inset 0 0 0 1px var(--stroke-2);
    overflow: hidden;
  }
  header {
    display: flex;
    align-items: center;
    padding: 16px 16px 8px 22px;
  }
  .title {
    flex: 1;
  }
  h2 {
    margin: 0;
    font-size: 17px;
  }
  .sub {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-top: 3px;
    font-size: 12px;
    color: var(--text-dim);
  }
  .chips {
    display: flex;
    gap: 6px;
    padding: 4px 22px 12px;
    flex-wrap: wrap;
  }
  .chips button {
    display: flex;
    align-items: center;
    gap: 6px;
    height: 28px;
    padding: 0 11px;
    border-radius: 14px;
    font-size: 12.5px;
    color: var(--text-dim);
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    transition: all 150ms var(--ease);
  }
  .chips button:hover {
    color: var(--text);
    background: var(--fill-2);
  }
  .chips button.sel {
    color: var(--text);
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .chips b {
    font-weight: 600;
    color: var(--text-faint);
  }
  .chips .sel b {
    color: var(--accent);
  }
  .chips .all {
    box-shadow: none;
    background: none;
  }
  .grow {
    flex: 1;
  }
  .list {
    flex: 1;
    overflow-y: auto;
    padding: 0 14px 8px;
  }
  .phead {
    display: flex;
    align-items: center;
    gap: 8px;
    width: 100%;
    height: 34px;
    margin-top: 6px;
    padding: 0 10px;
    border-radius: 8px;
    color: var(--warn);
    text-align: left;
  }
  .phead:hover {
    background: var(--fill-1);
  }
  .chev {
    display: inline-block;
    width: 10px;
    color: var(--text-faint);
    transition: transform 200ms var(--ease);
  }
  .chev.open {
    transform: rotate(90deg);
  }
  .pname {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    font-weight: 600;
    color: var(--text);
  }
  .pmeta {
    flex: none;
    font-size: 12px;
    color: var(--text-dim);
  }
  .lrow {
    display: grid;
    grid-template-columns: 22px 30px 1fr auto 80px 108px;
    align-items: center;
    gap: 12px;
    height: 52px;
    padding: 0 10px;
    border-radius: 10px;
    transition: background 150ms var(--ease), opacity 200ms var(--ease);
  }
  .lrow.nested {
    margin-left: 18px;
  }
  .lrow:hover {
    background: var(--fill-1);
  }
  .lrow.off {
    opacity: 0.55;
  }
  input[type="checkbox"] {
    width: 16px;
    height: 16px;
    accent-color: var(--accent);
  }
  .main {
    min-width: 0;
  }
  .fname {
    display: block;
    max-width: 100%;
    font-weight: 600;
    text-align: left;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .edited {
    font-weight: 400;
    color: var(--accent);
    font-size: 11.5px;
  }
  .rename {
    width: 100%;
    height: 26px;
    padding: 0 8px;
    border-radius: 6px;
    border: 0;
    outline: none;
    background: var(--fill-3);
    box-shadow: inset 0 0 0 1px var(--accent);
    user-select: text;
  }
  .url {
    font-size: 11.5px;
    color: var(--text-faint);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .tag {
    font-size: 11px;
    padding: 2px 8px;
    border-radius: 10px;
    color: var(--text-dim);
    background: var(--fill-2);
  }
  .tag.video {
    color: color-mix(in srgb, #ff8fb0 var(--hue), var(--shade));
  }
  .tag.hoster {
    color: var(--warn);
  }
  .tag.torrent,
  .tag.magnet {
    color: color-mix(in srgb, #6fe3c1 var(--hue), var(--shade));
  }
  .size {
    text-align: right;
    font-size: 12.5px;
    color: var(--text-dim);
  }
  .state {
    display: flex;
    align-items: center;
    gap: 7px;
    font-size: 12px;
    color: var(--text-dim);
  }
  .state .icon-btn {
    width: 22px;
    height: 22px;
    margin-left: auto;
  }
  .stext {
    white-space: nowrap;
  }
  .dot {
    flex: none;
    width: 9px;
    height: 9px;
    border-radius: 50%;
  }
  .dot.online {
    background: var(--ok);
    box-shadow: 0 0 10px color-mix(in srgb, var(--ok) 60%, transparent);
  }
  .dot.browser {
    background: var(--accent);
  }
  .dot.offline {
    background: var(--bad);
  }
  .dot.limited {
    background: var(--warn);
  }
  .dot.unsupported {
    background: var(--text-faint);
  }
  .spin {
    width: 12px;
    height: 12px;
    border-radius: 50%;
    border: 2px solid var(--fill-3);
    border-top-color: var(--accent);
    animation: spin 700ms linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  footer {
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 12px 16px 14px 22px;
    border-top: 1px solid var(--stroke);
  }
  .toggle {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-dim);
  }
  .sum {
    color: var(--text-dim);
    font-size: 12.5px;
    margin-right: 6px;
  }
</style>
