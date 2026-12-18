<!-- FOUNDATION STAND-IN. Task 6 in docs/UI-PLAN.md builds this screen (the cards and the queue). -->
<script lang="ts">
  import { get } from '../../lib/api';
  import type { Collection } from '../../lib/api/Collection';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { href } from '../../lib/router.svelte';
  import { choice } from '../../lib/state.svelte';
  import StandIn from '../StandIn.svelte';

  const collection = useLoad(() => get<Collection>('/api/collection'), { on: ['detection', 'birds'] });
</script>

<StandIn task={6} what="The Collection screen" />

{#if collection.error}
  <div class="empty">{collection.error}</div>
{:else if collection.data}
  {@const c = collection.data}
  <div class="muted small">{c.seen} seen · {c.heard} heard, not yet seen · {c.queue.length} waiting to be confirmed</div>
  <div class="grid">
    {#each c.birds.filter((b) => !choice(b.sci).ignored) as b (b.sci)}
      <a class="bird" href={href('bird', b.sci)}>
        <BirdPhoto sci={b.sci} size={56} grey={!choice(b.sci, b).seen} square />
        <span class="small">{b.com}</span>
      </a>
    {/each}
  </div>
{/if}

<style>
  .grid { display: grid; grid-template-columns: repeat(auto-fill, minmax(96px, 1fr)); gap: 10px; }
  .bird { display: flex; flex-direction: column; align-items: center; gap: 6px; padding: 10px 6px; border-radius: 14px; background: var(--card); color: var(--text); text-decoration: none; text-align: center; }
</style>
