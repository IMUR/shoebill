<script lang="ts">
  import { niceDate } from '../../lib/api';
  import type { TimelineMonth } from '../../lib/api/TimelineMonth';
  import Card from '../../lib/Card.svelte';
  import { navigate } from '../../lib/router.svelte';
  import { birdTint } from '../../lib/tint';
  import Pager from './Pager.svelte';

  let { month }: { month: TimelineMonth } = $props();
  const weekday = new Intl.DateTimeFormat(undefined, { weekday: 'short', timeZone: 'UTC' });
  // Sunday first, like the calendar in the design. 4 January 1970 was a Sunday.
  const headings = Array.from({ length: 7 }, (_, i) => weekday.format(Date.UTC(1970, 0, 4 + i)));
  let first = $derived(new Date(`${month.month}-01`));
  let title = $derived(first.toLocaleDateString(undefined, { month: 'long', year: 'numeric', timeZone: 'UTC' }));

  function adjacent(offset: number) {
    const d = new Date(first);
    d.setUTCMonth(d.getUTCMonth() + offset);
    return d.toISOString().slice(0, 7);
  }
  let prev = $derived(month.earliest && month.month > month.earliest.slice(0, 7) ? adjacent(-1) : null);
  let next = $derived(month.month < month.today.slice(0, 7) ? adjacent(1) : null);
</script>

<Pager unit="month" {title} {prev} {next} />

<Card pad={false}>
  <div class="col calendar">
    <div class="grid headings mono muted" aria-hidden="true">
      {#each headings as heading}<span>{heading}</span>{/each}
    </div>
    <div class="grid">
      {#each month.days as day, index (day.date)}
        {@const future = day.date > month.today}
        {@const ratio = day.total / Math.max(1, month.max_total)}
        {@const label = niceDate(day.date) + (future ? '' : `, ${day.total} ${day.total === 1 ? 'detection' : 'detections'}`) + (day.top ? `, most heard: ${day.top.com}` : '')}
        <button
          disabled={future}
          class:today={day.date === month.today}
          aria-current={day.date === month.today ? 'date' : undefined}
          class:dim={future}
          aria-label={label}
          title={label}
          style:grid-column-start={index === 0 ? first.getUTCDay() + 1 : undefined}
          style:background={future ? 'transparent' : day.total ? `rgba(240, 180, 76, ${0.22 + 0.78 * ratio})` : 'var(--line)'}
          onclick={() => navigate('timeline', 'day', day.date)}
        >
          <span class="number mono tiny">{Number(day.date.slice(-2))}</span>
          {#if day.top}
            <span class="dot" style:background={birdTint(day.top.sci)}></span>
            <span class="name" class:bright={ratio > 0.42}>{day.top.com}</span>
          {/if}
        </button>
      {/each}
    </div>
    {#if month.max_total}
      <p class="tiny muted">Brighter days were busier. <span class="narrow">The dot is that day’s most-heard bird.</span><span class="wide">Each day names its most-heard bird.</span> Tap a day to open it.</p>
    {:else}
      <p class="muted small">{month.month === month.today.slice(0, 7) ? 'Nothing heard yet this month.' : `Nothing was heard in ${title}.`}</p>
    {/if}
  </div>
</Card>

<style>
  .calendar { padding: 12px; gap: 8px; }
  .grid { display: grid; grid-template-columns: repeat(7, minmax(0, 1fr)); gap: 4px; }
  .headings { text-align: center; font-size: 11px; }
  button { display: flex; flex-direction: column; justify-content: space-between; align-items: flex-start; min-height: 52px; border-radius: 8px; padding: 4px 5px; overflow: hidden; }
  button:not(:disabled):hover { box-shadow: inset 0 0 0 2px var(--teal); }
  .today { box-shadow: inset 0 0 0 2px var(--text); }
  .number { background: #101518b3; border-radius: 4px; padding: 0 3px; }
  .dot { width: 10px; height: 10px; border-radius: 50%; border: 1px solid #10151866; }
  .name, .wide { display: none; }
  @media (min-width: 860px) {
    button { min-height: 76px; }
    .dot, .narrow { display: none; }
    .wide { display: inline; }
    .name { display: block; max-width: 100%; white-space: nowrap; text-overflow: ellipsis; overflow: hidden; font-size: 11px; line-height: 1.2; font-weight: 600; }
    .bright { color: var(--bg); }
  }
</style>
