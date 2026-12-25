<script lang="ts">
  import "../app.css";

  // Alle Bausteine der Themes: Eine neue Datei in css/ ist sofort dabei
  import.meta.glob("$lib/themes/css/**/*.css", { eager: true });
  let { children } = $props();
</script>

{@render children()}
