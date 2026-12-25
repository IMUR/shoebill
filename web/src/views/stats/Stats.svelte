<script lang="ts">
  import { get, hourLabel } from '../../lib/api';
  import type { Stats } from '../../lib/api/Stats';
  import { useLoad } from '../../lib/load.svelte';
  import { replace, route } from '../../lib/router.svelte';
  import { app } from '../../lib/state.svelte';
  import NewBirds from './NewBirds.svelte';
  import TimeOfDay from './TimeOfDay.svelte';
  import TopBirds from './TopBirds.svelte';

  const ranges = [7, 30, 60];
  const days = $derived(ranges.find((n) => String(n) === route.parts[1]) ?? 30);
  const stats = useLoad(() => {
    // The range rolls forward at midnight on the device, even on a quiet night.
    void app.today;
    return get<Stats>(`/api/stats?days=${days}`);
  }, { on: ['detection', 'birds'] });
</script>

<div class="seg small" role="group" aria-label="Stats period">
  {#each ranges as n (n)}
    <button class:on={days === n} aria-pressed={days === n} onclick={() => replace('stats', n)}>{n} days</button>
  {/each}
</div>

{#if stats.error}
  <div class="empty" role="alert">
    <p>{stats.error}</p>
    <button class="btn" onclick={stats.reload}>Try again</button>
  </div>
{:else if stats.data && stats.data.days === days}
  {@const s = stats.data}
  <dl class="tiles">
    <div><dt>Detections</dt><dd class="mono amber">{s.detections}</dd></div>
    <div><dt>Species</dt><dd class="mono amber">{s.species}</dd></div>
    <div><dt>Busiest hour</dt><dd class="mono amber">{s.busiest_hour === null ? '—' : hourLabel(s.busiest_hour)}</dd></div>
  </dl>

  <div class="charts">
    <TimeOfDay rows={s.by_hour} max={s.max_cell} />
    <TopBirds birds={s.top} />
  </div>
  <NewBirds from={s.from} growth={s.growth} arrivals={s.arrivals} />
{:else}
  <p class="muted" role="status">Loading stats…</p>
{/if}

<style>
  .seg { grid-template-columns: repeat(3, minmax(0, 1fr)); }
  .empty button { margin-top: 12px; }
  .tiles { margin: 0; display: flex; flex-wrap: wrap; gap: 8px; }
  .tiles div {
    flex: 1 1 96px; min-height: 64px; border-radius: 14px; background: var(--card); padding: 10px 12px;
    display: flex; flex-direction: column-reverse; justify-content: center; gap: 2px;
  }
  dt { font-size: 13px; color: var(--soft); }
  dd { margin: 0; font-size: 22px; line-height: 1.1; white-space: nowrap; }
  .charts { display: flex; flex-wrap: wrap; gap: 12px; align-items: flex-start; }
</style>
