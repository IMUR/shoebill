<!-- FOUNDATION STAND-IN. Task 5 in docs/UI-PLAN.md builds this screen (Day, Week, Month). -->
<script lang="ts">
  import { get } from '../../lib/api';
  import type { TimelineDay } from '../../lib/api/TimelineDay';
  import Card from '../../lib/Card.svelte';
  import HeatGrid from '../../lib/HeatGrid.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { replace, route } from '../../lib/router.svelte';
  import Tabs from '../../lib/Tabs.svelte';
  import StandIn from '../StandIn.svelte';

  const TABS = [
    { id: 'day', label: 'Day' },
    { id: 'week', label: 'Week' },
    { id: 'month', label: 'Month' },
  ];
  let tab = $derived(route.parts[1] === 'week' || route.parts[1] === 'month' ? route.parts[1] : 'day');
  const day = useLoad(() => get<TimelineDay>('/api/timeline/day'), { on: ['detection', 'birds'] });
</script>

<Tabs label="Timeline" tabs={TABS} value={tab} onchange={(id) => replace('timeline', id)} />
<StandIn task={5} what="The Timeline screen" />

{#if tab === 'day' && day.data}
  <Card label={`Today · ${day.data.total} detections`}>
    <HeatGrid rows={day.data.birds} max={day.data.max_cell} labelWidth={110} />
  </Card>
{/if}
