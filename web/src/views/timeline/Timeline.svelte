<script lang="ts">
  import { get } from '../../lib/api';
  import type { TimelineDay } from '../../lib/api/TimelineDay';
  import type { TimelineMonth } from '../../lib/api/TimelineMonth';
  import type { TimelineWeek } from '../../lib/api/TimelineWeek';
  import { useLoad } from '../../lib/load.svelte';
  import { replace, route } from '../../lib/router.svelte';
  import { app } from '../../lib/state.svelte';
  import Tabs from '../../lib/Tabs.svelte';
  import Day from './Day.svelte';
  import Month from './Month.svelte';
  import Week from './Week.svelte';

  const TABS = [
    { id: 'day', label: 'Day' },
    { id: 'week', label: 'Week' },
    { id: 'month', label: 'Month' },
  ];
  let tab = $derived(route.parts[1] === 'week' || route.parts[1] === 'month' ? route.parts[1] : 'day');

  // Periods are calendar dates on the recorder, not instants in the browser's time zone.
  // A bare tab follows the device across midnight. Ignore invalid or future bookmarks.
  function period() {
    const current = tab === 'month' ? app.today.slice(0, 7) : app.today;
    const requested = route.parts[2];
    if (requested && requested <= current) {
      const iso = tab === 'month' ? `${requested}-01` : requested;
      if (/^\d{4}-\d{2}-\d{2}$/.test(iso) && Number.isFinite(Date.parse(iso)) && new Date(iso).toISOString().startsWith(iso)) {
        return requested;
      }
    }
    return current;
  }

  // Switching back from a day opened in the calendar should restore that month.
  const visited = new Map<string, string>();
  $effect(() => {
    visited.set(tab, route.parts[2] ? period() : '');
  });
  function switchTab(id: string) {
    const at = visited.get(id);
    if (at) replace('timeline', id, at);
    else replace('timeline', id);
  }

  const timeline = useLoad(async () => {
    // Read the device date even for a fixed period: after midnight the calendar
    // needs to enable another day and the old Today becomes Yesterday.
    const at = period();
    if (tab === 'week') return { at, week: await get<TimelineWeek>(`/api/timeline/week?end=${at}`) };
    if (tab === 'month') return { at, month: await get<TimelineMonth>(`/api/timeline/month?month=${at}`) };
    return { at, day: await get<TimelineDay>(`/api/timeline/day?date=${at}`) };
  }, { on: ['detection', 'birds'] });

  // Keep live refreshes in place, but never show one period's cells under another date.
  let page = $derived(timeline.data?.at === period() ? timeline.data : null);
</script>

<Tabs label="Timeline" tabs={TABS} value={tab} onchange={switchTab} />

{#if timeline.error}
  <div class="empty" role="alert">
    <p>Could not load the timeline. {timeline.error}</p>
    <button class="btn" onclick={() => timeline.reload()}>Try again</button>
  </div>
{:else if tab === 'day' && page?.day}
  {#key page.day.date}<Day day={page.day} />{/key}
{:else if tab === 'week' && page?.week}
  {#key page.week.to}<Week week={page.week} />{/key}
{:else if tab === 'month' && page?.month}
  <Month month={page.month} />
{:else}
  <p class="muted small" role="status">Loading timeline…</p>
{/if}

<style>
  .empty button { margin-top: 12px; }
</style>
