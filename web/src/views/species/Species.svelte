<!--
  FOUNDATION STAND-IN. Task 3 in docs/UI-PLAN.md builds this screen:
  ActivityList, SpeciesRow and Ignored replace the old Today view used below.
-->
<script lang="ts">
  import { get } from '../../lib/api';
  import type { IgnoredList } from '../../lib/api/IgnoredList';
  import type { SpeciesList } from '../../lib/api/SpeciesList';
  import { useLoad } from '../../lib/load.svelte';
  import { replace, route } from '../../lib/router.svelte';
  import { app, notify } from '../../lib/state.svelte';
  import Tabs from '../../lib/Tabs.svelte';
  import StandIn from '../StandIn.svelte';
  import Live from './Live.svelte';
  import Today from './Today.svelte';

  const species = useLoad(() => get<SpeciesList>('/api/species'), { on: ['detection', 'birds'] });
  const ignored = useLoad(() => get<IgnoredList>('/api/species/ignored'), { on: ['rejection', 'birds'] });

  let tab = $derived(route.parts[1] === 'live' || route.parts[1] === 'ignored' ? route.parts[1] : 'activity');
  let tabs = $derived([
    { id: 'activity', label: 'Activity', count: species.data?.birds.length ?? null },
    { id: 'live', label: 'Live' },
    { id: 'ignored', label: 'Ignored', count: ignored.data?.birds.length ?? null },
  ]);
</script>

<Tabs label="Species" {tabs} value={tab} onchange={(id) => (id === 'activity' ? replace('species') : replace('species', id))} />

{#if tab === 'live'}
  <Live status={app.status} />
{:else if tab === 'ignored'}
  <StandIn task={3} what="The Ignored tab" />
{:else}
  <Today {notify} webOnly={app.webOnly} />
{/if}
