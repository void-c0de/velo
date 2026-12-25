<script lang="ts">
  import { tr } from "$lib/i18n.svelte";
  import { dl } from "$lib/downloads.svelte";
  import { KIND_LABEL } from "$lib/format";
  import { gsap } from "$lib/motion";
  import { theme } from "$lib/themes/theme.svelte";
  import type { Filter, Kind } from "$lib/types";
  import Icon from "./Icon.svelte";

  const status: { f: Filter; label: string; icon: string }[] = [
    { f: "all", label: "Alle", icon: "all" },
    { f: "active", label: "Aktiv", icon: "down" },
    { f: "queued", label: "Wartend & pausiert", icon: "clock" },
    { f: "done", label: "Fertig", icon: "done" },
    { f: "failed", label: "Fehler", icon: "alert" },
  ];
  const kinds: Kind[] = ["video", "audio", "archive", "program", "document", "image", "other"];

  let nav: HTMLElement;
  let pill: HTMLElement;

  // Die Markierung gleitet zum aktiven Eintrag
  $effect(() => {
    void dl.counts; // Kategorien darüber kommen und gehen
    void theme.rev; // jedes Theme hat eigene Abstände
    const el = nav?.querySelector<HTMLElement>(`[data-f="${dl.filter}"]`);
    if (!el || !pill) return;
    gsap.to(pill, { y: el.offsetTop, height: el.offsetHeight, duration: 0.45, ease: "power3.out" });
  });

  $effect(() => {
    gsap.from(nav.querySelectorAll("button"), { x: -8, opacity: 0, duration: 0.5, stagger: 0.025, ease: "power2.out", clearProps: "all" });
  });
</script>

<nav bind:this={nav}>
  <div class="pill" bind:this={pill}></div>
  {#each status as s}
    {@render entry(s.f, tr(s.label), s.icon)}
  {/each}
  <div class="section">{tr("Kategorien")}</div>
  {#each kinds as k}
    {#if dl.counts[k] || dl.filter === k}
      {@render entry(k, tr(KIND_LABEL[k]), k)}
    {/if}
  {/each}
  {#if dl.net.interface}
    <button class="net" class:bad={dl.net.blocked} onclick={() => (dl.settingsOpen = true)} title={tr("Netzwerkschnittstelle")}>
      <Icon name={dl.net.blocked ? "shield" : "shieldok"} />
      <span class="nt">
        <span class="n1">{dl.net.interface}</span>
        <span class="n2 num">{dl.net.blocked ? tr("Nicht verbunden · gesperrt") : tr("Gebunden · {ip}", { ip: dl.net.ip ?? "" })}</span>
      </span>
    </button>
  {/if}
</nav>

{#snippet entry(f: Filter, label: string, icon: string)}
  <button data-f={f} class:active={dl.filter === f} onclick={() => (dl.filter = f)}>
    <Icon name={icon} />
    <span class="label">{label}</span>
    {#if dl.counts[f]}
      <span class="count num" class:hot={f === "active"} class:bad={f === "failed"}>{dl.counts[f]}</span>
    {/if}
  </button>
{/snippet}

<style>
  nav {
    position: relative;
    width: 216px;
    flex-shrink: 0;
    padding: 6px 10px 16px;
    display: flex;
    flex-direction: column;
    gap: 2px;
    overflow-y: auto;
  }
  @media (max-width: 1100px) {
    nav {
      width: 184px;
    }
  }
  .pill {
    position: absolute;
    left: 10px;
    right: 10px;
    top: 0;
    border-radius: 8px;
    background: var(--fill-2);
    box-shadow: inset 0 0 0 1px var(--stroke);
    pointer-events: none;
  }
  .pill::before {
    content: "";
    position: absolute;
    left: 0;
    top: 50%;
    height: 16px;
    margin-top: -8px;
    width: 3px;
    border-radius: 3px;
    background: linear-gradient(var(--accent), var(--accent-2));
  }
  button {
    position: relative;
    display: flex;
    align-items: center;
    gap: 10px;
    height: 34px;
    padding: 0 10px 0 12px;
    border-radius: 8px;
    color: var(--text-dim);
    text-align: left;
    transition: color 160ms var(--ease), background 160ms var(--ease);
  }
  button:hover {
    color: var(--text);
    background: var(--fill-1);
  }
  button.active {
    color: var(--text);
    background: transparent;
  }
  .label {
    flex: 1;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .count {
    font-size: 11.5px;
    color: var(--text-faint);
    min-width: 18px;
    text-align: right;
  }
  .count.hot {
    color: var(--accent);
  }
  .count.bad {
    color: var(--bad);
  }
  .net {
    margin-top: auto;
    height: auto;
    padding: 9px 10px 9px 12px;
    color: var(--ok);
    background: color-mix(in srgb, var(--ok) 8%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--ok) 25%, transparent);
  }
  .net.bad {
    color: var(--bad);
    background: color-mix(in srgb, var(--bad) 10%, transparent);
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--bad) 35%, transparent);
    animation: alarm 1.6s ease-in-out infinite;
  }
  @keyframes alarm {
    50% {
      box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--bad) 80%, transparent), 0 0 18px color-mix(in srgb, var(--bad) 25%, transparent);
    }
  }
  .nt {
    display: flex;
    flex-direction: column;
    min-width: 0;
  }
  .n1 {
    color: var(--text);
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .n2 {
    font-size: 11px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
  .section {
    margin: 16px 12px 6px;
    font-size: 11px;
    letter-spacing: 0.06em;
    text-transform: uppercase;
    color: var(--text-faint);
  }
</style>
