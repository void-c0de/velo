<script lang="ts">
  // Kleines Icon-Set (Linien, 24er Raster). Ein Ort für alle Glyphen.
  // Strichstärke und Füllung tauscht der Baustein „icons“ (lib/themes/css/icons).
  let { name, size = 16 }: { name: string; size?: number } = $props();

  const P: Record<string, string> = {
    plus: "M12 5v14M5 12h14",
    pause: "M9 5v14M15 5v14",
    play: "M7 4.5v15l12-7.5z",
    retry: "M4 12a8 8 0 1 0 2.3-5.6M4 4v4.5h4.5",
    folder: "M3 7.5A1.5 1.5 0 0 1 4.5 6h4l2 2h9A1.5 1.5 0 0 1 21 9.5v8a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 17.5z",
    open: "M14 4h6v6M20 4l-9 9M18 14v4.5a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 4 18.5v-11A1.5 1.5 0 0 1 5.5 6H10",
    trash: "M4 7h16M9 7V4.5h6V7M6.5 7l1 12.5h9l1-12.5",
    close: "M6 6l12 12M18 6L6 18",
    search: "M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4",
    check: "M5 12.5l4.5 4.5L19 7.5",
    alert: "M12 8v5M12 16.5v.5M10.3 4.2L2.8 17.5A2 2 0 0 0 4.5 20.5h15a2 2 0 0 0 1.7-3L13.7 4.2a2 2 0 0 0-3.4 0z",
    bolt: "M13 3L5 13.5h6L10 21l8-10.5h-6z",
    gauge: "M4.5 16.5a8 8 0 1 1 15 0M12 13l4-4",
    all: "M4 6h16M4 12h16M4 18h16",
    down: "M12 4v12M6.5 11L12 16.5 17.5 11M5 20h14",
    clock: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM12 7v5l3 2",
    done: "M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18zM8 12.5l2.8 2.8L16 9.8",
    video: "M4 6.5h11a1.5 1.5 0 0 1 1.5 1.5v8A1.5 1.5 0 0 1 15 17.5H4A1.5 1.5 0 0 1 2.5 16V8A1.5 1.5 0 0 1 4 6.5zM16.5 10.5l5-3v9l-5-3",
    audio: "M9 18V5.5l11-2V16M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0zM20 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z",
    archive: "M3.5 4.5h17v4h-17zM5 8.5v10a1.5 1.5 0 0 0 1.5 1.5h11a1.5 1.5 0 0 0 1.5-1.5v-10M10 12.5h4",
    program: "M4 5h16v14H4zM4 9h16M7.5 13l2.5 2-2.5 2M12.5 17h4",
    document: "M6 3h8l4 4v14H6zM14 3v4h4M9 12h6M9 16h6",
    image: "M4 4h16v16H4zM4 16l5-5 4 4 3-3 4 4M15.5 9a1.5 1.5 0 1 0 0-.01",
    other: "M6 3h8l4 4v14H6zM14 3v4h4",
    gear: "M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6zM19.4 13.5l1.6 1.2-2 3.4-1.9-.7a7 7 0 0 1-2.2 1.3L14.5 21h-5l-.4-2.3a7 7 0 0 1-2.2-1.3l-1.9.7-2-3.4 1.6-1.2a7 7 0 0 1 0-3L3 9.3l2-3.4 1.9.7a7 7 0 0 1 2.2-1.3L9.5 3h5l.4 2.3a7 7 0 0 1 2.2 1.3l1.9-.7 2 3.4-1.6 1.2a7 7 0 0 1 0 3z",
    shield: "M12 3l7.5 3v5.5c0 4.5-3.2 8.2-7.5 9.5-4.3-1.3-7.5-5-7.5-9.5V6z",
    shieldok: "M12 3l7.5 3v5.5c0 4.5-3.2 8.2-7.5 9.5-4.3-1.3-7.5-5-7.5-9.5V6zM8.5 12l2.5 2.5 4.5-5",
    sort: "M7 5v14M3.5 15.5L7 19l3.5-3.5M13 7h8M13 12h6M13 17h4",
    chevron: "M9 6l6 6-6 6",
    copy: "M9 9h10.5v10.5H9zM15 9V4.5H4.5V15H9",
    link: "M10 14a4.5 4.5 0 0 0 6.4 0l3-3a4.5 4.5 0 0 0-6.4-6.4l-1 1M14 10a4.5 4.5 0 0 0-6.4 0l-3 3a4.5 4.5 0 0 0 6.4 6.4l1-1",
  };
  /** Umschlossene Formen, die der Baustein „icons“ zweifarbig füllen darf */
  const CLOSED = new Set("play folder trash alert bolt search clock done video audio archive program document image other gear shield shieldok copy".split(" "));
</script>

<svg
  class="icon"
  class:closed={CLOSED.has(name)}
  width={size}
  height={size}
  viewBox="0 0 24 24"
  fill="none"
  stroke="currentColor"
  stroke-width="1.7"
  stroke-linecap="round"
  stroke-linejoin="round"
  aria-hidden="true"
>
  <path d={P[name] ?? P.other} />
</svg>
