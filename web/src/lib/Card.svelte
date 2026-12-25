<!--
  A rounded panel, with an optional small heading. `class` goes on the panel
  itself, so a page can place it in its own layout.
-->
<script lang="ts">
  import type { Snippet } from 'svelte';

  let { label = '', pad = true, class: className = '', children }: { label?: string; pad?: boolean; class?: string; children: Snippet } = $props();
</script>

<section class="card {className}" class:pad>
  {#if label}<div class="label">{label}</div>{/if}
  {@render children()}
</section>

<style>
  section { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
</style>
