<script lang="ts">
  import { daysAgo, hourLabel, niceDate } from '../../lib/api';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { href } from '../../lib/router.svelte';
  import { app, type Bird } from '../../lib/state.svelte';

  let { bird, date, count, hour }: { bird: Bird; date: string; count: number; hour?: number } = $props();
  let ago = $derived(daysAgo(date, app.today));
  let day = $derived(ago === 0 ? 'Today' : ago === 1 ? 'Yesterday' : niceDate(date));
</script>

<section class="card row">
  <BirdPhoto sci={bird.sci} />
  <div class="grow" role="status" aria-atomic="true">
    <div class="name">{bird.com}</div>
    <div class="small">
      {#if hour !== undefined}{hourLabel(hour)} · {/if}{day} · heard {count.toLocaleString()} {count === 1 ? 'time' : 'times'}
    </div>
  </div>
  <a class="btn outline" aria-label={`Open bird card for ${bird.com}`} href={href('bird', bird.sci)}>
    Card <Icon name="right" size={16} />
  </a>
</section>

<style>
  section { position: sticky; bottom: 0; z-index: 1; border: 1px solid var(--teal); padding: 12px 12px 12px 14px; gap: 12px; }
  .name { font-weight: 600; overflow-wrap: anywhere; }
  .small { color: var(--soft); }
  a { padding: 0 12px; text-decoration: none; }
  a:hover { background: var(--amber-bg); }
</style>
