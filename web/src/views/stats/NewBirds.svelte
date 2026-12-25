<script lang="ts">
  import { pct, shortDate } from '../../lib/api';
  import type { Arrival } from '../../lib/api/Arrival';
  import type { GrowthDay } from '../../lib/api/GrowthDay';
  import Icon from '../../lib/Icon.svelte';
  import { href } from '../../lib/router.svelte';
  import { choice } from '../../lib/state.svelte';

  let { from, growth, arrivals }: { from: string; growth: GrowthDay[]; arrivals: Arrival[] } = $props();
  const visible = $derived(arrivals.filter((bird) => !choice(bird.sci).ignored));
  // Growth is cumulative, including birds first heard before this period.
  const known = $derived(growth.at(-1)?.known ?? 0);
</script>

<section class="card col">
  <h2 class="label">New birds over time</h2>
  {#if known}
    <div class="growth" role="img" aria-label={`Species known, day by day: ${growth[0].known} on ${shortDate(from)}, ${known} today`}>
      {#each growth as day (day.date)}
        <span
          class:fresh={day.new > 0}
          style:height={pct(day.known / known)}
          title={`${shortDate(day.date)}: ${day.known} species heard so far, ${day.new} new`}
        ></span>
      {/each}
    </div>
    <div class="axis mono muted"><time datetime={from}>{shortDate(from)}</time><span>Today</span></div>
    <p class="tiny muted">Bar height is how many species you had heard by that day. A bright bar is a day a new one arrived.</p>
  {/if}
  {#each visible as bird (bird.sci)}
    <a href={href('bird', bird.sci)}>
      <time class="mono small amber" datetime={bird.date}>{shortDate(bird.date)}</time>
      <span class="grow">{bird.com}</span>
      <Icon name="right" size={16} color="var(--muted)" />
    </a>
  {:else}
    <p class="none muted">No new birds in this period.</p>
  {/each}
</section>

<style>
  section { padding: 14px; gap: 8px; }
  h2 { font-weight: 400; }
  .growth { display: flex; align-items: flex-end; gap: 1px; height: 84px; }
  .growth span { flex: 1; min-width: 0; border-radius: 2px 2px 0 0; background: var(--edge); }
  .growth .fresh { background: var(--amber); }
  .axis { display: flex; justify-content: space-between; font-size: 11px; }
  .none { padding: 6px 0; }
  a {
    display: flex; align-items: center; gap: 12px; min-height: 44px; border-top: 1px solid var(--line);
    color: inherit; text-decoration: none;
  }
  a:hover { color: var(--amber); }
  a time { min-width: 56px; flex: none; }
  .grow { overflow-wrap: anywhere; }
</style>
