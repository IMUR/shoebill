<!-- One "name: value" line, as in Settings and on the bird card. Give `value`, or put anything inside. -->
<script lang="ts">
  import type { Snippet } from 'svelte';

  let { label, value = '', children }: { label: string; value?: string | number; children?: Snippet } = $props();
</script>

<div class="field">
  <span class="muted">{label}</span>
  <span class="value">{#if children}{@render children()}{:else}{value}{/if}</span>
</div>

<style>
  .field { display: flex; align-items: baseline; gap: 12px; padding: 10px 0; border-top: 1px solid var(--line); font-size: 14px; }
  .field:first-child { border-top: none; }
  .muted { flex: 1; min-width: 0; }
  .value { text-align: right; font-family: var(--mono); font-size: 13px; }
</style>
