<script lang="ts">
  import { dl } from "$lib/downloads.svelte";
  import { gsap } from "$lib/motion";
  import Icon from "./Icon.svelte";

  function slide(node: HTMLElement) {
    gsap.from(node, { x: 40, opacity: 0, duration: 0.45, ease: "back.out(1.6)" });
    return {
      destroy() {},
    };
  }

  // Svelte-Out-Transition mit GSAP-Kurve
  function out(node: HTMLElement) {
    return {
      duration: 260,
      tick: (t: number) => {
        const e = gsap.parseEase("power2.in")(1 - t);
        node.style.opacity = String(1 - e);
        node.style.transform = `translateX(${e * 40}px)`;
      },
    };
  }
</script>

<div class="toasts" role="status" aria-live="polite">
  {#each dl.toasts as t (t.id)}
    <div class="toast {t.kind}" use:slide out:out>
      <Icon name={t.kind === "error" ? "alert" : t.kind === "success" ? "check" : "bolt"} />
      <span>{t.text}</span>
      {#if t.action}<button class="mini" onclick={t.action.run}>{t.action.label}</button>{/if}
    </div>
  {/each}
</div>

<style>
  .toasts {
    position: fixed;
    right: 18px;
    bottom: 18px;
    z-index: 60;
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: flex-end;
    pointer-events: none;
  }
  .toast {
    display: flex;
    align-items: center;
    gap: 10px;
    max-width: 420px;
    padding: 11px 14px;
    border-radius: 12px;
    background: var(--pop);
    box-shadow: var(--shadow), inset 0 0 0 1px var(--stroke-2);
    font-size: 13px;
  }
  .toast.success {
    color: var(--ok);
  }
  .toast.error {
    color: var(--bad);
  }
  .toast.info {
    color: var(--accent);
  }
  .toast button {
    flex: none;
    padding: 3px 9px;
    border-radius: 7px;
    color: var(--text);
    background: var(--fill-3);
    pointer-events: auto;
  }
  .toast span {
    color: var(--text);
    overflow-wrap: anywhere;
  }
</style>
