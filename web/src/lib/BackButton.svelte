<!--
  Back to wherever you came from. `fallback` is where to go if this page was
  opened directly (a link, a reload): the address parts, e.g. ['collection'].
-->
<script lang="ts">
  import Icon from './Icon.svelte';
  import { back } from './router.svelte';

  let { fallback = [] }: { fallback?: (string | number)[] } = $props();
</script>

<button class="back" onclick={() => back(...fallback)}><Icon name="left" />Back</button>

<style>
  .back { display: inline-flex; align-items: center; gap: 6px; min-height: 44px; padding: 0 14px 0 8px; border-radius: 12px; border: 1px solid var(--edge); align-self: flex-start; }
  .back:hover { color: var(--text); }
</style>
