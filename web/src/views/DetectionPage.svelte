<!-- A phone or a direct link needs the recording and the bird's initial star.
     In the desktop list both are already available to DetectionDetail. -->
<script lang="ts">
  import { get } from '../lib/api';
  import type { BirdCard } from '../lib/api/BirdCard';
  import type { Detection } from '../lib/api/Detection';
  import { useLoad } from '../lib/load.svelte';
  import { back } from '../lib/router.svelte';
  import DetectionDetail from './species/DetectionDetail.svelte';

  let { id }: { id: number } = $props();
  const det = useLoad(() => get<Detection>(`/api/detections/${id}`));
  const card = useLoad(async () => det.data ? get<BirdCard>(`/api/birds/card?sci=${encodeURIComponent(det.data.sci)}`) : null);
</script>

{#if det.error}
  <div class="empty">{det.error}</div>
{:else if det.data}
  <DetectionDetail det={det.data} starred={card.data?.state.starred} ondelete={() => back('species')} />
  {#if card.error}<div class="small muted">Could not load favorites. {card.error}</div>{/if}
{:else}
  <div class="empty">Loading…</div>
{/if}
