<script lang="ts">
  import { report } from "$lib/errors";
  import { tr } from "$lib/i18n.svelte";
  import ActionBar from "$lib/components/ActionBar.svelte";
  import ArchiveDialog from "$lib/components/ArchiveDialog.svelte";
  import ExtensionHint from "$lib/components/ExtensionHint.svelte";
  import ArchiveJobs from "$lib/components/ArchiveJobs.svelte";
  import BrowserJobs from "$lib/components/BrowserJobs.svelte";
  import ContextMenu from "$lib/components/ContextMenu.svelte";
  import TitleBar from "$lib/TitleBar.svelte";
  import Customizer from "$lib/components/Customizer.svelte";
  import DetailPanel from "$lib/components/DetailPanel.svelte";
  import DownloadList from "$lib/components/DownloadList.svelte";
  import DropOverlay from "$lib/components/DropOverlay.svelte";
  import Sidebar from "$lib/components/Sidebar.svelte";
  import FileJobs from "$lib/components/FileJobs.svelte";
  import LinkGrabber from "$lib/components/LinkGrabber.svelte";
  import PartPick from "$lib/components/PartPick.svelte";
  import PerfOverlay from "$lib/components/PerfOverlay.svelte";
  import DuplicateDialog from "$lib/components/DuplicateDialog.svelte";
  import ReloadDialog from "$lib/components/ReloadDialog.svelte";
  import RemoveDialog from "$lib/components/RemoveDialog.svelte";
  import RenameDialog from "$lib/components/RenameDialog.svelte";
  import SettingsDialog from "$lib/components/SettingsDialog.svelte";
  import Toasts from "$lib/components/Toasts.svelte";
  import Toolbar from "$lib/components/Toolbar.svelte";
  import ThemeStage from "$lib/components/ThemeStage.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { extension } from "$lib/extension.svelte";
  import { dialogOpen, inField, inPanel, isReload, isTyping, listFocus, nativeDialogOpen, onButton, rowOf } from "$lib/focus";
  import { keyAction, rowToFold } from "$lib/keys";
  import { grabber } from "$lib/linkgrabber.svelte";
  import { gsap, reduced } from "$lib/motion";
  import { pick } from "$lib/themes/pick.svelte";
  import { theme } from "$lib/themes/theme.svelte";
  import { untrack } from "svelte";
  import { slide } from "svelte/transition";

  let addInput = $state<HTMLInputElement>();
  let searchInput = $state<HTMLInputElement>();
  let content: HTMLElement;

  /** Fehler der Oberfläche, die sonst niemand sieht. Das Protokoll fasst Wiederholungen zusammen. */
  const onFault = (what: unknown) => void report(what);

  $effect(() => theme.apply());
  // Vorschau in der Entwicklung: Themes von außen umschalten
  if (import.meta.env.DEV) Object.assign(window, { velo: { theme, dl, pick } });

  // Genau einmal: Sonst meldete ein Sprachwechsel alles ein zweites Mal an und lüde alte Einstellungen über neue
  $effect(() => untrack(() => {
    extension.start().catch(onFault);
    dl.init().catch((e) => dl.toast("error", tr("Start fehlgeschlagen: {error}", { error: report(e) })));
    gsap.from(content, { opacity: 0, y: 8, duration: 0.6, ease: "power3.out", clearProps: "all" });
  }));

  // Strg+V außerhalb eines Eingabefelds: Links aus der Zwischenablage direkt laden
  function onPaste(e: ClipboardEvent) {
    if (nativeDialogOpen() || dl.settingsOpen || isTyping(e)) return;
    const text = e.clipboardData?.getData("text/plain") ?? "";
    const html = e.clipboardData?.getData("text/html") ?? "";
    if (text.trim() || html.trim()) {
      e.preventDefault();
      dl.addFromText(text, html).catch((err) => dl.toast("error", report(err)));
    }
  }

  function onKey(e: KeyboardEvent) {
    const focus = rowOf(e.target);
    const row = dl.rowForKey(focus, listFocus.framed);
    const action = keyAction(e, { dialog: dialogOpen(), field: inField(e) || inPanel(e), button: onButton(e), row, marked: dl.markedItems.length });
    if (!action) return;
    if (action === "select") {
      if (dl.selectByKey(e)) e.preventDefault();
      return;
    }
    // Wählt nichts aus: Ohne Paket soll die Taste gar nichts tun
    if (typeof action === "object" && "fold" in action) {
      if (dl.fold(action.fold, rowToFold(focus, listFocus.framed, dl.selected))) e.preventDefault();
      return;
    }
    // Markierter Text wird ganz normal kopiert
    if (action === "copy" && getSelection()?.toString()) return;
    e.preventDefault();
    if (row !== null && !["settings", "add", "search"].includes(String(action))) dl.selected = row;
    if (typeof action === "object") void dl.move(dl.markedItems.map((i) => i.id), action.move);
    else if (!e.repeat) run[action]();
  }

  const run = {
    settings: () => (dl.settingsOpen = true),
    add: () => addInput?.focus(),
    search: () => (searchInput?.focus(), searchInput?.select()),
    remove: () => dl.removeSelected(),
    delete: () => dl.removeSelected(true),
    copy: () => dl.copyLinks(dl.markedItems.map((i) => i.id)),
    activate: () => dl.activate(),
    folder: () => {
      // Bei einem Paket der erste Teil
      const it = dl.selectedItem ?? dl.markedPack?.parts[0];
      if (it) void dl.showInFolder(it.id);
    },
    toggle: () => dl.togglePause(),
    rename: () => dl.selectedItem && dl.files.askRename(dl.selectedItem.id),
    mark: () => {},
  };
</script>

<svelte:window onpagehide={() => theme.flush()} onerror={(e: Event | string) => onFault(e instanceof ErrorEvent ? e.message : e)} onunhandledrejection={(e) => onFault(e.reason)} onpaste={onPaste} onkeydown={onKey} onkeydowncapture={(e) => import.meta.env.PROD && isReload(e) && e.preventDefault()} />

{#if theme.look}<ThemeStage look={theme.look} />{/if}
<div class="shell">
  <TitleBar />
  <div class="content" class:narrow={theme.customizing} bind:this={content} inert={dl.settingsOpen || grabber.open}>
    <Sidebar />
    <main>
      <Toolbar bind:addInput bind:searchInput />
      <ExtensionHint />
      <BrowserJobs />
      <ArchiveJobs />
      <FileJobs />
      <ActionBar />
      <DownloadList />
    </main>
    <DetailPanel />
    <!-- Hält der Leiste „Aussehen“ Platz frei. Sie selbst steht fest, damit sie beim Ausprobieren nicht wandert. -->
    {#if theme.customizing}<div class="room" transition:slide={{ axis: "x", duration: reduced() ? 0 : 320 }}></div>{/if}
  </div>
</div>
{#if theme.customizing}<Customizer inert={dl.settingsOpen || grabber.open} />{/if}
<DropOverlay />
<SettingsDialog />
<LinkGrabber />
<PerfOverlay />
<PartPick />
<ContextMenu />
<RemoveDialog />
<ReloadDialog />
<RenameDialog />
<DuplicateDialog />
<ArchiveDialog />
<Toasts />

<style>
  .shell {
    height: 100vh;
    display: flex;
    flex-direction: column;
  }
  .content {
    flex: 1;
    min-height: 0;
    display: flex;
  }
  .room {
    flex: none;
    width: 344px;
  }
  /* Neben der Leiste ist nur auf breiten Fenstern Platz für die Details */
  @media (max-width: 1320px) {
    .narrow > :global(aside) {
      display: none;
    }
  }
  main {
    container: main / inline-size;
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
  }
</style>
