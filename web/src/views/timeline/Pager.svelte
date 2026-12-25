<script lang="ts">
  import Icon from '../../lib/Icon.svelte';
  import { replace } from '../../lib/router.svelte';
  import { app } from '../../lib/state.svelte';

  let { unit, title, prev, next }: {
    unit: 'day' | 'week' | 'month';
    title: string;
    prev: string | null;
    next: string | null;
  } = $props();

  function go(to: string | null) {
    if (!to) return;
    const current = unit === 'month' ? app.today.slice(0, 7) : app.today;
    if (to === current) replace('timeline', unit);
    else replace('timeline', unit, to);
  }
</script>

<div class="row" class:compact={unit === 'week'}>
  <button class="btn" aria-label={`Earlier ${unit}`} disabled={!prev} onclick={() => go(prev)}>
    <Icon name="left" size={20} />
  </button>
  <div class="grow" class:label={unit === 'week'} class:title={unit !== 'week'} aria-live="polite">{title}</div>
  <button class="btn" aria-label={`Later ${unit}`} disabled={!next} onclick={() => go(next)}>
    <Icon name="right" size={20} />
  </button>
</div>

<style>
  .title { text-align: center; }
  button { padding: 0 12px; }
  button:disabled { color: var(--edge); opacity: 1; }
  button:not(:disabled):hover { border-color: var(--amber); color: var(--amber); }
  .compact { gap: 4px; margin-block: -6px; }
  .compact .label { order: -1; }
  .compact button { min-height: 40px; width: 40px; padding: 0; border-color: transparent; }
</style>
