<script lang="ts">
  import type { BirdCount } from '../../lib/api/BirdCount';
  import { href } from '../../lib/router.svelte';
  import { choice } from '../../lib/state.svelte';
  import { birdTint } from '../../lib/tint';

  let { birds }: { birds: BirdCount[] } = $props();
  const visible = $derived(birds.filter((bird) => !choice(bird.sci).ignored));
  const most = $derived(visible[0]?.count || 1);
</script>

<section class="card col">
  <h2 class="label">Most heard</h2>
  {#each visible as bird (bird.sci)}
    <a href={href('bird', bird.sci)} title={bird.com}>
      <span class="row">
        <span class="grow">{bird.com}</span>
        <span class="mono small">{bird.count}</span>
      </span>
      <span class="bar">
        <span style:width={`${Math.max(3, Math.round(bird.count / most * 100))}%`} style:background={birdTint(bird.sci)}></span>
      </span>
    </a>
  {:else}
    <p class="muted">No detections in this period.</p>
  {/each}
</section>

<style>
  section { flex: 1 1 280px; min-width: 0; padding: 14px; gap: 2px; }
  h2 { font-weight: 400; padding-bottom: 6px; }
  a {
    display: flex; flex-direction: column; gap: 5px; justify-content: center; min-height: 44px;
    padding: 4px 0; color: inherit; text-decoration: none;
  }
  a:hover { color: var(--amber); }
  .row { gap: 8px; }
  .grow { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
</style>
