<script lang="ts">
  import { get } from '../../lib/api';
  import type { Collection } from '../../lib/api/Collection';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { href } from '../../lib/router.svelte';
  import { choice } from '../../lib/state.svelte';
  import { birdTint } from '../../lib/tint';
  import ConfirmQueue from './ConfirmQueue.svelte';

  const collection = useLoad(() => get<Collection>('/api/collection'), { on: ['detection', 'birds'] });

  // Count the same choices the cards show, including changes still on their way to the device.
  let birds = $derived((collection.data?.birds ?? []).filter((b) => !choice(b.sci).ignored));
  let seenCount = $derived(birds.filter((b) => choice(b.sci, b).seen).length);
</script>

{#if collection.error}
  <div class="empty" role="alert">
    <p>{collection.error}</p>
    <button class="btn" onclick={collection.reload}>Try again</button>
  </div>
{:else if !collection.data}
  <div class="empty" role="status">Loading collection…</div>
{:else if !birds.length}
  <div class="empty">No birds in your collection yet. Birds you hear will appear here.</div>
{:else}
  <p class="summary" aria-live="polite">{seenCount} seen · {birds.length - seenCount} heard, not yet seen</p>
  <ConfirmQueue queue={collection.data.queue} />
  <div class="grid">
    {#each birds as bird (bird.sci)}
      {@const seen = choice(bird.sci, bird).seen}
      <a class="bird" class:seen style:--tint={birdTint(bird.sci)} href={href('bird', bird.sci)}>
        <BirdPhoto sci={bird.sci} size={56} grey={!seen} bare />
        <span class="name small">{bird.com}</span>
        <span class="state mono muted">{seen ? 'Seen' : 'Heard'}</span>
      </a>
    {/each}
  </div>
{/if}

<style>
  .empty .btn { margin-top: 12px; }
  .summary { color: var(--soft); }
  .grid { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 10px; }
  .bird {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 8px;
    padding: 14px 6px 12px;
    border-radius: 16px;
    border: 1px dashed var(--edge);
    background: #141b20;
    color: var(--muted);
    text-align: center;
    text-decoration: none;
  }
  .bird.seen { border: 1px solid var(--tint); background: color-mix(in srgb, var(--tint) 18%, transparent); color: var(--text); }
  .bird:hover { border-color: var(--text); }
  .name { line-height: 1.25; min-height: 33px; overflow-wrap: anywhere; }
  .state { font-size: 11px; margin-top: auto; }

  @media (min-width: 500px) {
    .grid { grid-template-columns: repeat(auto-fill, minmax(110px, 1fr)); }
  }
  @media (min-width: 1120px) {
    .grid { grid-template-columns: repeat(7, minmax(0, 1fr)); }
  }
</style>
