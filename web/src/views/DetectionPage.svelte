<!--
  One detection on its own page: #/detection/<id>.
  FOUNDATION VERSION: it wraps the first UI's Detail view. Task 3 in
  docs/UI-PLAN.md reworks it (Spectrogram component, Favorite, Open bird card).
-->
<script lang="ts">
  import { get } from '../lib/api';
  import type { BirdCard } from '../lib/api/BirdCard';
  import type { Detection } from '../lib/api/Detection';
  import { useLoad } from '../lib/load.svelte';
  import { back } from '../lib/router.svelte';
  import { choice, deleteDetection, ignore, setStarred } from '../lib/state.svelte';
  import Detail from './Detail.svelte';

  let { id }: { id: number } = $props();

  const det = useLoad(() => get<Detection>(`/api/detections/${id}`));
  const card = useLoad(async () => (det.data ? get<BirdCard>(`/api/birds/card?sci=${encodeURIComponent(det.data.sci)}`) : null), { on: ['birds'] });

  let bird = $derived(det.data && card.data ? { kind: card.data.kind, starred: choice(det.data.sci, card.data.state).starred } : null);
  const leave = () => back('species');
</script>

{#if det.error}
  <div class="empty">{det.error}</div>
{:else if !det.data}
  <div class="empty">Loading…</div>
{:else}
  {@const d = det.data}
  <Detail
    det={d}
    {bird}
    onclose={leave}
    onstar={() => setStarred(d, !bird?.starred)}
    onignore={async () => (await ignore(d)) && leave()}
    ondelete={async () => (await deleteDetection(d)) && leave()}
  />
{/if}
