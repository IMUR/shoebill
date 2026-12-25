<script lang="ts">
  import { niceDate } from '../../lib/api';
  import type { TimelineDay } from '../../lib/api/TimelineDay';
  import Card from '../../lib/Card.svelte';
  import HeatGrid from '../../lib/HeatGrid.svelte';
  import { app, choice } from '../../lib/state.svelte';
  import Pager from './Pager.svelte';
  import Selection from './Selection.svelte';

  let { day }: { day: TimelineDay } = $props();
  let title = $derived((day.is_today ? 'Today · ' : '') + niceDate(day.date) +
    (day.date.slice(0, 4) === app.today.slice(0, 4) ? '' : ` ${day.date.slice(0, 4)}`));
  let rows = $derived(day.birds.filter(bird => !choice(bird.sci).ignored));
  let picked = $state<{ sci: string; hour: number } | null>(null);
  let selected = $derived(rows.find(row => row.sci === picked?.sci));
</script>

<Pager unit="day" {title} prev={day.prev} next={day.next ?? (day.is_today ? null : app.today)} />

<Card pad={false}>
  <div class="col hours">
    <div class="label">Heard through the day</div>
    {#if rows.length}
      <HeatGrid
        {rows}
        max={day.max_cell}
        labelWidth={92}
        {picked}
        onpick={({ sci }, hour) => picked = picked?.sci === sci && picked.hour === hour ? null : { sci, hour }}
      />
      <p class="tiny muted">Tap a square to see the bird and the hour. Brighter means heard more often.</p>
    {:else}
      <p class="quiet muted">{day.is_today ? 'Nothing heard yet today.' : 'Nothing was heard on this day.'}</p>
    {/if}
  </div>
</Card>

{#if picked && selected && selected.hours[picked.hour]}
  <Selection bird={selected} date={day.date} hour={picked.hour} count={selected.hours[picked.hour]} />
{/if}

<style>
  .hours { padding: 14px; }
  .quiet { padding: 20px 0; text-align: center; }
  @media (min-width: 860px) {
    .hours { --heat-label: 150px; }
  }
</style>
