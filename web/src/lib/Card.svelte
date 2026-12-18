<!-- A rounded panel, with an optional small heading. -->
<script lang="ts">
  import type { Snippet } from 'svelte';

  let { label = '', pad = true, children }: { label?: string; pad?: boolean; children: Snippet } = $props();
</script>

<section class="card" class:pad>
  {#if label}<div class="label">{label}</div>{/if}
  {@render children()}
</section>

<style>
  section { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
</style>
