<script lang="ts">
  import { daysAgo, niceDate } from '../../lib/api';
  import type { QueueItem } from '../../lib/api/QueueItem';
  import { href } from '../../lib/router.svelte';
  import { app, choice, setAside, setSeen } from '../../lib/state.svelte';

  let { queue }: { queue: QueueItem[] } = $props();

  // The server decides which birds are new. Hide a row as soon as the user answers.
  let waiting = $derived(queue.filter((bird) => {
    const state = choice(bird.sci);
    return !state.seen && !state.skipped && !state.ignored;
  }));

  function firstHeard(date: string) {
    const ago = daysAgo(date, app.today);
    return ago === 0 ? 'today' : ago === 1 ? 'yesterday' : niceDate(date);
  }
</script>

{#if waiting.length}
  <section class="card queue" aria-labelledby="queue-heading">
    <h2 id="queue-heading" class="label">New. Have you seen them?</h2>
    {#each waiting as bird (bird.sci)}
      <div class="entry row wrap">
        <a href={href('bird', bird.sci)}>
          <span class="name">{bird.com}</span>
          <span class="small muted">First heard {firstHeard(bird.first_date)}</span>
        </a>
        <div class="actions row">
          <button class="btn primary" aria-label={`Seen it: ${bird.com}`} onclick={() => setSeen(bird, true)}>Seen it</button>
          <button class="btn" aria-label={`Later: ${bird.com}`} onclick={() => setAside(bird)}>Later</button>
        </div>
      </div>
    {/each}
  </section>
{/if}

<style>
  .queue { display: flex; flex-direction: column; gap: 4px; padding: 14px 16px; border: 1px solid var(--amber); }
  h2.label { color: var(--amber); font-weight: 400; }
  .entry { gap: 8px 12px; padding: 10px 0; border-top: 1px solid var(--line); }
  a { flex: 1 1 110px; min-width: 0; min-height: 44px; display: flex; flex-direction: column; justify-content: center; color: inherit; text-decoration: none; overflow-wrap: anywhere; }
  a:hover .name { color: var(--amber); }
  .name { font-weight: 600; }
  .actions { gap: 12px; margin-left: auto; }
  .btn { padding: 0 12px; }
</style>
