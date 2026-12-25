<script lang="ts">
  import type { HourRow } from '../../lib/api/HourRow';
  import HeatGrid from '../../lib/HeatGrid.svelte';
  import { choice } from '../../lib/state.svelte';

  let { rows, max }: { rows: HourRow[]; max: number } = $props();
  const visible = $derived(rows.filter((row) => !choice(row.sci).ignored));
</script>

<section class="card col">
  <h2 class="label">When each bird is heard</h2>
  {#if visible.length}
    <HeatGrid rows={visible} {max} labelWidth={92} />
  {:else}
    <p class="muted">No birds heard in this period.</p>
  {/if}
</section>

<style>
  section { flex: 2 1 320px; min-width: 0; padding: 14px; }
  h2 { font-weight: 400; }
  @media (min-width: 860px) {
    section { --heat-label: 150px; }
  }
</style>
