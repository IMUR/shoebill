<!-- FOUNDATION STAND-IN. Task 4 in docs/UI-PLAN.md builds this page (search, the list, Add). -->
<script lang="ts">
  import { get } from '../../lib/api';
  import type { LocalBirds } from '../../lib/api/LocalBirds';
  import BackButton from '../../lib/BackButton.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import StandIn from '../StandIn.svelte';

  const local = useLoad(() => get<LocalBirds>('/api/birds/local'), { on: ['birds'] });
</script>

<BackButton fallback={['settings']} />
<StandIn task={4} what="The Local birds page" />
{#if local.data}
  <div class="muted small">{local.data.birds.length} birds on the list{local.data.place ? ` for ${local.data.place}` : ''}.</div>
{/if}
