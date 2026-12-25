<script lang="ts">
  import { report } from "$lib/errors";
  import { tr, type LangSetting } from "$lib/i18n.svelte";
  import { invoke } from "@tauri-apps/api/core";
  import { revealItemInDir } from "@tauri-apps/plugin-opener";
  import { tick } from "svelte";
  import { dl } from "$lib/downloads.svelte";
  import { modal, nativeDialogOpen } from "$lib/focus";
  import { parseFolder } from "$lib/folder";
  import { grabber } from "$lib/linkgrabber.svelte";
  import { dropsProtection, InterfaceProbe, probeHint, savedStatus, SEARCHING } from "$lib/interfaces";
  import { gsap } from "$lib/motion";
  import { theme } from "$lib/themes/theme.svelte";
  import type { NetInterface, Settings } from "$lib/types";
  import ConfirmDialog from "./ConfirmDialog.svelte";
  import Icon from "./Icon.svelte";
  import ExtensionSettings from "./ExtensionSettings.svelte";
  import HelpSettings from "./HelpSettings.svelte";
  import ThemeCard from "./ThemeCard.svelte";
  import UpdateSettings from "./UpdateSettings.svelte";
  import HosterAccounts from "./HosterAccounts.svelte";

  let backdrop = $state<HTMLElement>();
  let card = $state<HTMLElement>();
  let probe = $state(SEARCHING);
  const adapters = new InterfaceProbe(() => invoke<NetInterface[]>("list_interfaces"), (s) => (probe = s));
  let askAll: ConfirmDialog;
  let choosing = $state(false);
  let visible = $state(false);

  // Öffnen/Schließen mit GSAP
  $effect(() => {
    if (dl.settingsOpen && !visible) {
      visible = true;
      tick().then(() => {
        if (!backdrop || !card) return;
        gsap.fromTo(backdrop, { opacity: 0 }, { opacity: 1, duration: 0.25 });
        gsap.fromTo(card, { opacity: 0, y: 18, scale: 0.97 }, { opacity: 1, y: 0, scale: 1, duration: 0.5, ease: "power3.out" });
        gsap.from(card.querySelectorAll("section"), { opacity: 0, y: 10, duration: 0.45, stagger: 0.05, delay: 0.08, ease: "power2.out" });
      });
    } else if (!dl.settingsOpen && visible) {
      if (!backdrop || !card) {
        visible = false;
        return;
      }
      gsap.to(card, { opacity: 0, y: 10, scale: 0.98, duration: 0.2, ease: "power2.in" });
      gsap.to(backdrop, { opacity: 0, duration: 0.25, onComplete: () => (visible = false) });
    }
  });

  // Schnittstellen-Liste aktuell halten, solange der Dialog offen ist
  $effect(() => {
    if (!dl.settingsOpen) return;
    resetDir();
    adapters.poll();
    const t = setInterval(() => adapters.poll(), 2000);
    return () => clearInterval(t);
  });

  const s = $derived(dl.settings);
  const hint = $derived(probeHint(probe));
  const saved = $derived(s?.interface ? savedStatus(s.interface, probe) : null);

  function chooseInterface(name: string | null) {
    const from = dl.settings?.interface ?? null;
    if (from === name) return;
    if (dropsProtection(from, name)) askAll.show();
    else void dl.saveSettings({ interface: name });
  }

  function mainIp(i: NetInterface) {
    return i.ips.find((a) => !a.includes(":")) ?? i.ips[0] ?? "";
  }

  /** Eingabe im Speicherort, solange sie noch nicht gespeichert ist */
  let dirDraft = $state<string | null>(null);
  let dirError = $state("");

  function resetDir() {
    dirDraft = null;
    dirError = "";
  }

  function commitDir() {
    if (dirDraft === null) return;
    const r = parseFolder(dirDraft);
    if ("error" in r) {
      dirError = r.error;
      return;
    }
    resetDir();
    void dl.setDownloadDir(r.path);
  }

  function dirKey(e: KeyboardEvent) {
    if (e.key === "Enter") commitDir();
    else if (e.key === "Escape" && dirDraft !== null) {
      // Erst die Eingabe verwerfen, nicht gleich die Einstellungen schließen
      e.stopPropagation();
      resetDir();
    }
  }

  async function showDir() {
    try {
      await revealItemInDir(dl.settings!.download_dir);
    } catch (e) {
      dl.toast("error", tr("Der Ordner lässt sich nicht zeigen: {error}", { error: report(e) }));
    }
  }

  async function chooseDir() {
    if (choosing) return;
    choosing = true;
    resetDir();
    await dl.chooseDownloadDir();
    choosing = false;
  }

  function close() {
    dl.settingsOpen = false;
  }

  /** Weiter in der Leiste am Rand. Der Dialog geht ohne Ausblenden, sonst holte er sich danach den Fokus zurück. */
  async function customize() {
    close();
    await tick(); // Das Fenster ist erst jetzt wieder frei, vorher ginge der Fokus nicht zurück ans Zahnrad
    visible = false;
    await tick();
    theme.customizing = true;
  }
</script>

<svelte:window onkeydown={(e) => e.key === "Escape" && dl.settingsOpen && !grabber.open && !nativeDialogOpen() && close()} />

{#if visible && s}
  <div class="backdrop" bind:this={backdrop} onclick={close} role="presentation"></div>
  <div class="card" bind:this={card} use:modal role="dialog" aria-modal="true" aria-label={tr("Einstellungen")}>
    <header>
      <h2>{tr("Einstellungen")}</h2>
      <button class="icon-btn" aria-label={tr("Schließen")} onclick={close}><Icon name="close" /></button>
    </header>

    <div class="scroll">
      <section>
        <h3>{tr("Netzwerkschnittstelle")}</h3>
        <p class="hint">
          {tr("Velo lädt nur über die gewählte Schnittstelle, z. B. deinen VPN-Adapter. Fällt sie weg, stoppt Velo sofort alle Downloads (Kill-Switch) und lädt nicht über die normale Leitung weiter.")}
        </p>
        <div class="ifaces" role="radiogroup" aria-label={tr("Netzwerkschnittstelle")}>
          <button role="radio" aria-checked={!s.interface} class:sel={!s.interface} onclick={() => chooseInterface(null)}>
            <span class="dot"></span>
            <span class="iname">{tr("Alle Schnittstellen")}</span>
            <span class="ip">{tr("Standard")}</span>
          </button>
          {#each probe.list as i (i.name)}
            <button role="radio" aria-checked={s.interface === i.name} class:sel={s.interface === i.name} onclick={() => chooseInterface(i.name)}>
              <span class="dot"></span>
              <span class="iname">{i.name}</span>
              <span class="ip num">{mainIp(i)}</span>
            </button>
          {/each}
          {#if saved === "missing" || saved === "checking"}
            <button role="radio" aria-checked="true" class="sel" class:bad={saved === "missing"}>
              <span class="dot"></span>
              <span class="iname">{s.interface}</span>
              <span class="ip">{tr(saved === "missing" ? "nicht verbunden" : "wird geprüft")}</span>
            </button>
          {/if}
        </div>
        {#if hint}
          <div class="probe" role="status">
            <span>{hint.text}</span>
            {#if hint.retry}<button class="btn" onclick={() => adapters.retry()}>{tr("Erneut versuchen")}</button>{/if}
          </div>
        {/if}
        {#if s.interface}
          <div class="status" class:bad={dl.net.blocked}>
            <Icon name={dl.net.blocked ? "alert" : "check"} size={14} />
            {#if dl.net.blocked}
              {tr("Gesperrt: „{name}“ ist nicht verbunden. Es wird nichts geladen.", { name: s.interface })}
            {:else}
              {tr("Gebunden an {ip}", { ip: dl.net.ip ?? "" })}
            {/if}
          </div>
        {/if}
        <p class="hint small">{tr("DNS-Anfragen laufen weiter über das System, wie bei qBittorrent.")}</p>
      </section>

      <section>
        <h3>{tr("Aussehen")}</h3>
        <button class="look" onclick={customize}>
          <span class="shot"><ThemeCard blocks={theme.settled} accent={theme.swapped.includes("accent") ? theme.settings.own.accent : null} height={78} /></span>
          <span class="about">
            <span class="l">{tr("Aussehen anpassen")}</span>
            <span class="d">{tr("Themes, Farben, Hintergrund und jeden Knopf einzeln")}</span>
          </span>
          <Icon name="chevron" />
        </button>
      </section>

      <section>
        <h3>Downloads</h3>
        <label class="range">
          <span>{tr(s.auto_parallel ? "Gleichzeitige Downloads (mindestens)" : "Gleichzeitige Downloads")}</span>
          <!-- Gespeichert wird erst beim Loslassen, sonst hielten Zwischenwerte Downloads an -->
          <input type="range" min="1" max="20" value={s.max_parallel} oninput={(e) => dl.previewSettings({ max_parallel: +e.currentTarget.value })} onchange={(e) => dl.saveSettings({ max_parallel: +e.currentTarget.value })} />
          <span class="val num">{s.max_parallel}</span>
        </label>
        <label class="check auto">
          <input type="checkbox" checked={s.auto_parallel} onchange={(e) => dl.saveSettings({ auto_parallel: e.currentTarget.checked })} />
          <span>{tr("Leitung automatisch auslasten")}</span>
        </label>
        <p class="hint small auto-hint">
          {tr("Velo startet weitere Downloads (bis 20), solange das Gesamttempo dadurch steigt. Aus: nie mehr als oben eingestellt.")}
        </p>
        <label class="range">
          <span>{tr("Verbindungen pro Download")}</span>
          <input type="range" min="1" max="32" value={s.connections} oninput={(e) => dl.previewSettings({ connections: +e.currentTarget.value })} onchange={(e) => dl.saveSettings({ connections: +e.currentTarget.value })} />
          <span class="val num">{s.connections}</span>
        </label>
        <p class="hint small">{tr("Velo passt die Verbindungen pro Server automatisch an, wenn ein Server weniger erlaubt.")}</p>
        <label class="dir-label" for="download-dir">{tr("Speicherort")}</label>
        <div class="dir">
          <input
            id="download-dir"
            type="text"
            value={dirDraft ?? s.download_dir}
            title={s.download_dir}
            spellcheck="false"
            autocomplete="off"
            aria-invalid={!!dirError}
            aria-describedby={dirError ? "dir-error" : undefined}
            oninput={(e) => { dirDraft = e.currentTarget.value; dirError = ""; }}
            onkeydown={dirKey}
            onblur={commitDir}
          />
          <button class="btn" disabled={choosing} onclick={chooseDir}>{tr("Ändern …")}</button>
          <button class="btn" title={tr("Ordner im Explorer zeigen")} onclick={showDir}>{tr("Zeigen")}</button>
        </div>
        {#if dirError}<p class="dir-error" id="dir-error" role="alert">{dirError}</p>{/if}
        <p class="hint small">
          {tr("Gilt für neue Downloads, vorhandene bleiben, wo sie sind. Downloads aus dem Browser landen in dem Ordner, den der Browser vorgibt.")}
        </p>
      </section>

      <section>
        <h3>{tr("Archive")}</h3>
        <label class="choice">
          <span>{tr("Fertige Archive entpacken")}</span>
          <select value={s.unpack} onchange={(e) => dl.saveSettings({ unpack: e.currentTarget.value as Settings["unpack"] })}>
            <option value="ask">{tr("Fragen")}</option>
            <option value="auto">{tr("Automatisch")}</option>
            <option value="never">{tr("Nie")}</option>
          </select>
        </label>
        <p class="hint small">{tr("Gemerkte Passwörter probiert Velo von selbst.")}</p>
        <label class="choice">
          <span>{tr("Archivteile nach dem Entpacken")}</span>
          <select value={s.after_unpack} onchange={(e) => dl.saveSettings({ after_unpack: e.currentTarget.value as Settings["after_unpack"] })}>
            <option value="keep">{tr("Liegen lassen")}</option>
            <option value="trash">{tr("In den Papierkorb")}</option>
            <option value="delete">{tr("Löschen")}</option>
          </select>
        </label>
        <p class="hint small">
          {tr("Nur nach fehlerfreiem Entpacken und nur Teile aus deiner Liste. Die Einträge verschwinden dann auch.")}
          {#if s.after_unpack === "delete"}{tr("Gelöschtes lässt sich nicht zurückholen.")}{/if}
        </p>
      </section>

      <ExtensionSettings />

      <HosterAccounts />

      <UpdateSettings />

      <section>
        <h3>System</h3>
        <label class="choice">
          <span>{tr("Sprache")}</span>
          <select value={s.language ?? "auto"} onchange={(e) => dl.saveSettings({ language: e.currentTarget.value as LangSetting })}>
            <option value="auto">{tr("Wie Windows")}</option>
            <option value="de" lang="de">Deutsch</option>
            <option value="en" lang="en">English</option>
          </select>
        </label>
        <label class="check">
          <input type="checkbox" checked={s.autostart} onchange={(e) => dl.saveSettings({ autostart: e.currentTarget.checked })} />
          <span>{tr("Mit Windows starten")} <span class="hint small">{tr("(unsichtbar im Tray, Downloads laufen weiter)")}</span></span>
        </label>
        <label class="check">
          <input type="checkbox" checked={s.keep_awake} onchange={(e) => dl.saveSettings({ keep_awake: e.currentTarget.checked })} />
          <span>{tr("PC wach halten, solange Velo lädt oder entpackt")} <span class="hint small">{tr("(der Bildschirm darf ausgehen)")}</span></span>
        </label>
        <label class="check">
          <input type="checkbox" checked={s.notify} onchange={(e) => dl.saveSettings({ notify: e.currentTarget.checked })} />
          <span>{tr("Benachrichtigen, wenn alles fertig ist oder etwas fehlschlägt")} <span class="hint small">{tr("(nur wenn Velo nicht im Vordergrund ist)")}</span></span>
        </label>
      </section>

      <HelpSettings />
    </div>
  </div>
{/if}

<ConfirmDialog
  bind:this={askAll}
  title={tr("VPN-Schutz aufheben?")}
  confirm={tr("Schutz aufheben")}
  cancel={tr("Adapter behalten")}
  onconfirm={() => dl.saveSettings({ interface: null })}
>
  <p>{tr("Velo lädt dann über jede Verbindung, auch wenn „{name}“ getrennt ist. Der Kill-Switch ist damit aus.", { name: s?.interface ?? "" })}</p>
</ConfirmDialog>

<style>
  .probe {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-top: 10px;
    font-size: 12.5px;
    color: var(--text-dim);
  }
  .probe span {
    min-width: 0;
    overflow-wrap: anywhere;
  }
  .check {
    display: flex;
    align-items: center;
    gap: 10px;
    cursor: pointer;
  }
  .check + .check {
    margin-top: 10px;
  }
  .check input {
    flex: none;
    width: 16px;
    height: 16px;
    accent-color: var(--accent);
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
    width: min(560px, calc(100vw - 40px));
    max-height: calc(100vh - 80px);
    display: flex;
    flex-direction: column;
    border-radius: 18px;
    background: var(--pop-2);
    box-shadow: 0 24px 70px rgba(0, 0, 0, 0.5), inset 0 0 0 1px var(--stroke-2);
  }
  header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 16px 16px 6px 22px;
  }
  h2 {
    margin: 0;
    font-size: 17px;
  }
  .scroll {
    overflow-y: auto;
    padding: 6px 22px 22px;
    display: flex;
    flex-direction: column;
    gap: 22px;
  }
  .check.auto {
    margin-top: 4px;
  }
  .hint.small.auto-hint {
    margin: 4px 0 8px 26px;
  }
  .scroll :global(h3) {
    margin: 0 0 6px;
    font-size: 11.5px;
    letter-spacing: 0.05em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
  .hint {
    margin: 0 0 10px;
    color: var(--text-dim);
    font-size: 12.5px;
    line-height: 1.45;
  }
  .hint.small {
    margin: 8px 0 0;
    font-size: 11.5px;
    color: var(--text-faint);
  }
  .ifaces {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }
  .ifaces button {
    display: flex;
    align-items: center;
    gap: 10px;
    height: 38px;
    padding: 0 12px;
    border-radius: 9px;
    text-align: left;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    transition: background 150ms var(--ease), box-shadow 150ms var(--ease);
  }
  .ifaces button:hover {
    background: var(--fill-2);
  }
  .ifaces button.sel {
    background: var(--accent-soft);
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .ifaces button.bad {
    background: color-mix(in srgb, var(--bad) 10%, transparent);
    box-shadow: inset 0 0 0 1px var(--bad);
  }
  .dot {
    width: 14px;
    height: 14px;
    border-radius: 50%;
    box-shadow: inset 0 0 0 1.5px var(--text-faint);
    flex-shrink: 0;
    transition: box-shadow 200ms var(--ease);
  }
  .sel .dot {
    box-shadow: inset 0 0 0 4px var(--accent);
  }
  .bad .dot {
    box-shadow: inset 0 0 0 4px var(--bad);
  }
  .iname {
    flex: 1;
    font-weight: 600;
  }
  .ip {
    font-size: 12px;
    color: var(--text-dim);
  }
  .bad .ip {
    color: var(--bad);
  }
  .status {
    display: flex;
    align-items: center;
    gap: 7px;
    margin-top: 10px;
    font-size: 12.5px;
    color: var(--ok);
  }
  .status.bad {
    color: var(--bad);
  }
  .look {
    display: flex;
    align-items: center;
    gap: 14px;
    width: 100%;
    padding: 10px 14px 10px 10px;
    border-radius: 12px;
    text-align: left;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke);
    transition: background 150ms var(--ease);
  }
  .look:hover {
    background: var(--fill-2);
  }
  .shot {
    flex: none;
    width: 132px;
  }
  .about {
    flex: 1;
    display: grid;
    gap: 3px;
  }
  .about .l {
    font-weight: 600;
  }
  .about .d {
    font-size: 12px;
    color: var(--text-dim);
  }
  .range {
    display: grid;
    grid-template-columns: 235px 1fr 30px;
    align-items: center;
    gap: 12px;
    height: 36px;
    color: var(--text-dim);
  }
  .val {
    text-align: right;
    color: var(--text);
    font-weight: 600;
  }
  input[type="range"] {
    -webkit-appearance: none;
    appearance: none;
    height: 4px;
    border-radius: 4px;
    background: var(--fill-3);
    outline: none;
  }
  input[type="range"]::-webkit-slider-thumb {
    -webkit-appearance: none;
    width: 16px;
    height: 16px;
    border-radius: 50%;
    background: linear-gradient(135deg, var(--accent), var(--accent-2));
    box-shadow: 0 2px 8px var(--knob);
    transition: transform 150ms var(--ease);
  }
  input[type="range"]::-webkit-slider-thumb:hover {
    transform: scale(1.2);
  }
  .choice {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 12px;
    margin-bottom: 10px;
    color: var(--text-dim);
  }
  .hint + .choice {
    margin-top: 14px;
  }
  .choice select {
    height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: 8px;
    background: var(--control);
    color: var(--text);
    font: inherit;
  }
  .choice option {
    background: var(--option);
  }
  .dir-label {
    display: block;
    margin: 14px 0 6px;
    color: var(--text-dim);
  }
  .dir {
    display: flex;
    gap: 8px;
  }
  .dir input {
    flex: 1;
    min-width: 0;
    height: 32px;
    padding: 0 10px;
    border: 0;
    border-radius: 8px;
    background: var(--fill-1);
    box-shadow: inset 0 0 0 1px var(--stroke-2);
    text-overflow: ellipsis;
    user-select: text;
  }
  .dir input:focus {
    outline: none;
    box-shadow: inset 0 0 0 1px var(--accent);
  }
  .dir input[aria-invalid="true"] {
    box-shadow: inset 0 0 0 1px var(--bad);
  }
  .dir-error {
    margin: 6px 0 0;
    font-size: 12.5px;
    color: var(--bad);
  }
</style>
