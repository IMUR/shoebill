<script module lang="ts">
  // Keep the reader's place when coming back from a recording or a bird card.
  let sort = $state('recent');
  let favoritesOnly = $state(false);
  const options = [
    { id: 'recent', label: 'Recent' },
    { id: 'most', label: 'Most heard' },
    { id: 'az', label: 'A to Z' },
  ];
</script>

<script lang="ts">
  import type { Detection } from '../../lib/api/Detection';
  import type { SpeciesRow as Bird } from '../../lib/api/SpeciesRow';
  import Icon from '../../lib/Icon.svelte';
  import SortMenu from '../../lib/SortMenu.svelte';
  import { choice } from '../../lib/state.svelte';
  import SpeciesRow from './SpeciesRow.svelte';

  let { birds, selectedId, onpick }: { birds: Bird[]; selectedId?: number; onpick?: (det: Detection) => void } = $props();
  let favorites = $derived(birds.filter((b) => choice(b.sci, { starred: b.starred }).starred));
  let rows = $derived.by(() => {
    const list = favoritesOnly ? favorites : birds;
    if (sort === 'most') return [...list].sort((a, b) => b.count - a.count);
    if (sort === 'az') return [...list].sort((a, b) => a.com.localeCompare(b.com));
    return list; // The server sends newest first.
  });
</script>

<div class="row controls">
  <SortMenu label="Sort" {options} value={sort} onchange={(id) => (sort = id)} />
  <button class="btn" class:on={favoritesOnly} aria-pressed={favoritesOnly} onclick={() => (favoritesOnly = !favoritesOnly)}>
    <Icon name="star" filled={favoritesOnly} color="var(--amber)" />Favorites · {favorites.length}
  </button>
</div>

{#each rows as bird (bird.sci)}
  <SpeciesRow {bird} {selectedId} {onpick} />
{:else}
  <div class="empty">{favoritesOnly ? 'No favorites match. Tap the star on a bird.' : 'No birds heard yet.'}</div>
{/each}

<style>
  .controls { gap: 8px; flex-wrap: wrap; }
  .controls .btn { min-height: 40px; padding: 0 10px; gap: 6px; font-size: 14px; }
</style>
