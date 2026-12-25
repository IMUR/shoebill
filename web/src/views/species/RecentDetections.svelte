<script lang="ts">
  import { get } from '../../lib/api';
  import type { BirdDetections } from '../../lib/api/BirdDetections';
  import type { Detection } from '../../lib/api/Detection';
  import DetectionRow from '../../lib/DetectionRow.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { app } from '../../lib/state.svelte';

  let { sci, selectedId, onpick }: { sci: string; selectedId?: number; onpick?: (det: Detection) => void } = $props();
  // Only expanded rows fetch recordings or listen for updates.
  const recent = useLoad(() => get<BirdDetections>(`/api/birds/detections?sci=${encodeURIComponent(sci)}&limit=6`), {
    on: ['detection', 'birds'],
    every: app.webOnly ? 15000 : undefined,
  });
</script>

{#if recent.error}
  <div class="small muted">{recent.error}</div>
{:else if recent.loading}
  <div class="small muted">Loading…</div>
{:else}
  {#each recent.data?.detections ?? [] as det (det.id)}
    <DetectionRow {det} {onpick} selected={selectedId === det.id} />
  {:else}
    <div class="small muted">No detections.</div>
  {/each}
{/if}
