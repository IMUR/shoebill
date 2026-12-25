<script module lang="ts">
  import { SvelteSet } from 'svelte/reactivity';
  const expanded = new SvelteSet<string>();
</script>

<script lang="ts">
  import { lastHeard } from '../../lib/api';
  import type { Detection } from '../../lib/api/Detection';
  import type { SpeciesRow } from '../../lib/api/SpeciesRow';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import FavoriteButton from '../../lib/FavoriteButton.svelte';
  import Icon from '../../lib/Icon.svelte';
  import IgnoreButton from '../../lib/IgnoreButton.svelte';
  import { href } from '../../lib/router.svelte';
  import { app } from '../../lib/state.svelte';
  import RecentDetections from './RecentDetections.svelte';

  let { bird, selectedId, onpick }: { bird: SpeciesRow; selectedId?: number; onpick?: (det: Detection) => void } = $props();
  let open = $derived(expanded.has(bird.sci));

  function toggle() {
    if (open) expanded.delete(bird.sci);
    else expanded.add(bird.sci);
  }
</script>

<section class="card">
  <div class="row heading">
    <button class="row grow" aria-expanded={open} onclick={toggle}>
      <Icon name={open ? 'down' : 'right'} color="var(--muted)" />
      <BirdPhoto sci={bird.sci} size={34} />
      <span class="grow">
        <span class="name">{bird.com}</span>
        <span class="tiny muted">{lastHeard(bird.last.date, bird.last.time, app.today)}</span>
      </span>
    </button>
    <FavoriteButton sci={bird.sci} com={bird.com} starred={bird.starred} />
    <IgnoreButton sci={bird.sci} com={bird.com} />
  </div>
  {#if open}
    <div class="details">
      <i>{bird.sci}</i>
      <RecentDetections sci={bird.sci} {selectedId} {onpick} />
      <a class="btn" href={href('bird', bird.sci)}>Open bird card <Icon name="right" size={16} /></a>
    </div>
  {/if}
</section>

<style>
  .heading { gap: 0; padding-right: 4px; }
  .heading > button { min-height: 60px; gap: 8px; padding: 8px 2px 8px 8px; text-align: left; }
  .heading :global(.icon-btn) { width: 36px; color: var(--muted); }
  .heading :global(button:focus-visible) { outline-offset: -3px; }
  .name { display: block; font-weight: 600; font-size: 16px; line-height: 1.25; overflow-wrap: anywhere; }
  .details { padding: 0 16px 12px; }
  i { display: block; font-size: 14px; color: var(--soft); padding-bottom: 6px; }
  a { width: 100%; margin-top: 8px; text-decoration: none; color: inherit; }
</style>
