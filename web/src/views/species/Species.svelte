<script lang="ts">
  import { MediaQuery } from 'svelte/reactivity';
  import { get, on } from '../../lib/api';
  import type { Detection } from '../../lib/api/Detection';
  import type { IgnoredList } from '../../lib/api/IgnoredList';
  import type { SpeciesList } from '../../lib/api/SpeciesList';
  import { useLoad } from '../../lib/load.svelte';
  import { replace, route } from '../../lib/router.svelte';
  import { app, choice } from '../../lib/state.svelte';
  import Tabs from '../../lib/Tabs.svelte';
  import ActivityList from './ActivityList.svelte';
  import DetectionDetail from './DetectionDetail.svelte';
  import Ignored from './Ignored.svelte';
  import Live from './Live.svelte';

  const species = useLoad(() => get<SpeciesList>('/api/species'), { on: ['detection', 'birds'] });
  const ignored = useLoad(() => get<IgnoredList>('/api/species/ignored'), { on: ['rejection', 'birds'] });
  const wide = new MediaQuery('(min-width: 1000px)');
  let selected = $state<Detection | null>(null);
  let birds = $derived(species.data?.birds.filter((b) => !choice(b.sci).ignored));
  let hidden = $derived(ignored.data?.birds.filter((b) => {
    const state = choice(b.sci, { ignored: b.explicit });
    return b.explicit ? state.ignored : !state.added;
  }));
  let selectedBird = $derived(birds?.find((b) => b.sci === selected?.sci));
  let tab = $derived(route.parts[1] === 'live' || route.parts[1] === 'ignored' ? route.parts[1] : 'activity');
  let tabs = $derived([
    { id: 'activity', label: 'Activity', count: birds?.length ?? null },
    { id: 'live', label: 'Live' },
    { id: 'ignored', label: 'Ignored', count: hidden?.length ?? null },
  ]);

  // A separate recorder writes to the database without announcing detections.
  $effect(() => {
    if (!app.webOnly) return;
    const timer = setInterval(() => !document.hidden && species.reload(), 15000);
    return () => clearInterval(timer);
  });

  function pick(det: Detection) {
    selected = det;
  }
  function close() {
    selected = null;
  }
  $effect(() => on('birds', (event: { deleted?: number }) => {
    if (selected && event.deleted === selected.id) close();
  }));
  $effect(() => {
    if (selected && (!wide.current || !selectedBird)) close();
  });
</script>

<div class="species">
  <div class="list col">
    <Tabs label="Species" {tabs} value={tab} onchange={(id) => (id === 'activity' ? replace('species') : replace('species', id))} />
    {#if tab === 'live'}
      {#if app.webOnly}
        <div class="empty">Nothing to show.</div>
      {:else if app.status}
        <Live status={app.status} />
      {:else}
        <div class="empty">{app.offline || 'Loading…'}</div>
      {/if}
    {:else if tab === 'ignored'}
      {#if ignored.error}<div class="empty">{ignored.error}</div>{/if}
      {#if hidden}
        <Ignored birds={hidden} />
      {:else if ignored.loading}
        <div class="empty">Loading…</div>
      {/if}
    {:else}
      {#if species.error}<div class="empty">{species.error}</div>{/if}
      {#if birds}
        <ActivityList {birds} selectedId={selected?.id} onpick={wide.current ? pick : undefined} />
      {:else if species.loading}
        <div class="empty">Loading…</div>
      {/if}
    {/if}
  </div>
  {#if wide.current}
    <aside aria-label="Detection">
      {#if selected && selectedBird}
        {#key selected.id}
          <DetectionDetail det={selected} starred={selectedBird.starred} onclose={close} />
        {/key}
      {:else}
        <div class="empty">Open a bird and pick a detection to play it here. The Live tab shows what the microphone hears now.</div>
      {/if}
    </aside>
  {/if}
</div>

<style>
  .species { display: flex; align-items: flex-start; gap: 24px; }
  .list { min-width: 0; flex: 1 1 360px; gap: 12px; }
  aside { min-width: 0; flex: 1.3 1 420px; position: sticky; top: 0; }
  aside .empty { padding: 32px 16px; }
  @media (min-width: 1000px) {
    .list { gap: 10px; }
  }
</style>
