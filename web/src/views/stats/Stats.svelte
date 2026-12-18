<!-- FOUNDATION STAND-IN. Task 7 in docs/UI-PLAN.md builds this screen (the tiles and three charts). -->
<script lang="ts">
  import { get, hourLabel } from '../../lib/api';
  import type { Stats } from '../../lib/api/Stats';
  import Card from '../../lib/Card.svelte';
  import Field from '../../lib/Field.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import StandIn from '../StandIn.svelte';

  const stats = useLoad(() => get<Stats>('/api/stats?days=30'), { on: ['detection', 'birds'] });
</script>

<StandIn task={7} what="The Stats screen" />

{#if stats.error}
  <div class="empty">{stats.error}</div>
{:else if stats.data}
  {@const s = stats.data}
  <Card label="Last 30 days">
    <Field label="Detections" value={s.detections} />
    <Field label="Species" value={s.species} />
    <Field label="Busiest hour" value={s.busiest_hour == null ? '—' : hourLabel(s.busiest_hour)} />
  </Card>
{/if}
