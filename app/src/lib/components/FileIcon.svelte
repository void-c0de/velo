<script lang="ts">
  import type { Kind } from "$lib/types";
  import Icon from "./Icon.svelte";

  let { kind, size = 38 }: { kind: Kind; size?: number } = $props();

  const HUE: Record<Kind, [string, string]> = {
    video: ["#ff7a9c", "#ff9f6b"],
    audio: ["#6fe3c1", "#4fb4ff"],
    archive: ["#ffcf6b", "#ff9a52"],
    program: ["#7c9cff", "#b38cff"],
    document: ["#7fd0ff", "#6f8dff"],
    image: ["#d38cff", "#ff8fd8"],
    other: ["#9aa3b5", "#6f7789"],
  };
</script>

<div
  class="fi"
  style:width="{size}px"
  style:height="{size}px"
  style:--a={HUE[kind][0]}
  style:--b={HUE[kind][1]}
>
  <Icon name={kind} size={Math.round(size * 0.47)} />
</div>

<style>
  .fi {
    flex-shrink: 0;
    border-radius: 11px;
    display: grid;
    place-items: center;
    color: color-mix(in srgb, var(--a) var(--hue), var(--shade));
    background:
      radial-gradient(120% 120% at 0% 0%, color-mix(in srgb, var(--a) 30%, transparent), transparent 60%),
      linear-gradient(135deg, color-mix(in srgb, var(--a) 16%, transparent), color-mix(in srgb, var(--b) 10%, transparent));
    box-shadow: inset 0 0 0 1px color-mix(in srgb, var(--a) 28%, transparent);
  }
</style>
