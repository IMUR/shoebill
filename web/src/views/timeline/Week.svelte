<script lang="ts">
  import { niceDate, shortDate } from '../../lib/api';
  import type { TimelineWeek } from '../../lib/api/TimelineWeek';
  import Card from '../../lib/Card.svelte';
  import { href } from '../../lib/router.svelte';
  import { choice } from '../../lib/state.svelte';
  import { birdTint } from '../../lib/tint';
  import Pager from './Pager.svelte';
  import Selection from './Selection.svelte';

  let { week }: { week: TimelineWeek } = $props();
  const weekday = new Intl.DateTimeFormat(undefined, { weekday: 'short', timeZone: 'UTC' });
  const limit = 6;

  function shift(date: string, days: number) {
    const d = new Date(date);
    d.setUTCDate(d.getUTCDate() + days);
    return d.toISOString().slice(0, 10);
  }
  function initials(name: string) {
    const words = name.trim().split(/\s+/);
    return (words.length === 1 ? words[0].slice(0, 2) : words[0][0] + words[words.length - 1][0]).toUpperCase();
  }

  let title = $derived(week.to === week.today ? 'Last 7 days' : `${shortDate(week.from)} – ${shortDate(week.to)}` +
    (week.to.slice(0, 4) === week.today.slice(0, 4) ? '' : ` ${week.to.slice(0, 4)}`));
  let prev = $derived(week.earliest && week.earliest < week.from ? shift(week.to, -7) : null);
  let next = $derived.by(() => {
    if (week.to >= week.today) return null;
    const end = shift(week.to, 7);
    return end < week.today ? end : week.today;
  });
  let columns = $derived(week.days.map(day => ({ ...day, birds: day.birds.filter(bird => !choice(bird.sci).ignored) })));
  let picked = $state<{ sci: string; date: string } | null>(null);
  let selected = $derived(columns.find(day => day.date === picked?.date)?.birds.find(bird => bird.sci === picked?.sci));
</script>

<Card pad={false}>
  <div class="col week">
    <Pager unit="week" {title} {prev} {next} />
    <div class="days">
      {#each columns as day (day.date)}
        {@const date = niceDate(day.date)}
        {@const url = href('timeline', 'day', day.date)}
        <div class="stack">
          <a href={url} class="date" class:today={day.date === week.today}
            aria-current={day.date === week.today ? 'date' : undefined}
            aria-label={`Open ${date}, ${day.total} ${day.total === 1 ? 'detection' : 'detections'}`}
          >
            <span class="tiny">{weekday.format(new Date(day.date))}</span>
            <span class="mono">{Number(day.date.slice(-2))}</span>
          </a>
          {#each day.birds.slice(0, limit) as bird (bird.sci)}
            {@const label = `${bird.com}, ${date}, heard ${bird.count} ${bird.count === 1 ? 'time' : 'times'}`}
            {@const active = picked?.date === day.date && picked.sci === bird.sci}
            <button
              class="bird mono tiny"
              style:background={birdTint(bird.sci)}
              aria-pressed={active}
              aria-label={label}
              title={label}
              onclick={() => picked = active ? null : { sci: bird.sci, date: day.date }}
            >{initials(bird.com)}</button>
          {/each}
          {#if day.birds.length > limit}
            <a class="more mono tiny muted" href={url} aria-label={`Open ${date} to see ${day.birds.length - limit} more birds`}>+{day.birds.length - limit}</a>
          {:else}
            <span class="more"></span>
          {/if}
          <span class="total mono tiny">{day.total}</span>
        </div>
      {/each}
    </div>
    {#if columns.some(day => day.birds.length)}
      <p class="tiny muted">Most heard at the top. The number under each day is its detections. Tap a bird, or tap a date to open that day.</p>
    {:else}
      <p class="muted small">Nothing was heard on these days.</p>
    {/if}
  </div>
</Card>

{#if picked && selected}
  <Selection bird={selected} date={picked.date} count={selected.count} />
{/if}

<style>
  .week { padding: 12px; }
  .days { display: grid; grid-template-columns: repeat(7, minmax(0, 1fr)); gap: 4px; align-items: start; }
  .stack { display: flex; flex-direction: column; align-items: center; gap: 6px; color: var(--soft); }
  a { text-decoration: none; }
  .date { display: flex; flex-direction: column; align-items: center; justify-content: center; width: 100%; min-height: 44px; border-radius: 10px; color: inherit; }
  .today, a:hover { color: var(--amber); }
  .date:hover { background: var(--line); }
  .bird { width: min(38px, 100%); aspect-ratio: 1; border-radius: 50%; font-weight: 600; color: var(--bg); }
  .bird:hover { filter: brightness(1.1); }
  .bird[aria-pressed='true'] { box-shadow: 0 0 0 2px var(--text); }
  .more { min-height: 16px; width: 100%; text-align: center; }
  .total { width: 100%; text-align: center; border-top: 1px solid var(--line); padding-top: 6px; }
</style>
