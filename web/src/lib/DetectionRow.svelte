<!--
  One saved detection on a line: when, how sure, and a way in.
  By default it links to the detection's own page. Give `onpick` instead when
  the screen shows the detection beside the list (the desktop layout).
-->
<script lang="ts">
  import { niceWhen } from './api';
  import type { Detection } from './api/Detection';
  import ConfidenceBar from './ConfidenceBar.svelte';
  import Icon from './Icon.svelte';
  import { href } from './router.svelte';
  import { app } from './state.svelte';

  let { det, onpick, selected = false }: { det: Detection; onpick?: (det: Detection) => void; selected?: boolean } = $props();
</script>

{#snippet inside()}
  <span class="mono when">{niceWhen(det.date, det.time, app.today)}</span>
  <ConfidenceBar value={det.confidence} />
  <Icon name="right" size={16} color="var(--muted)" />
{/snippet}

{#if onpick}
  <button class="det" class:selected aria-pressed={selected} onclick={() => onpick(det)}>{@render inside()}</button>
{:else}
  <a class="det" href={href('detection', det.id)}>{@render inside()}</a>
{/if}

<style>
  .det { width: 100%; min-height: 44px; padding: 8px 0; display: flex; align-items: center; gap: 10px; border-top: 1px solid var(--line); color: var(--soft); text-decoration: none; text-align: left; }
  .det:hover, .selected { color: var(--amber); }
  .when { font-size: 13px; width: 164px; flex: none; white-space: nowrap; }
</style>
