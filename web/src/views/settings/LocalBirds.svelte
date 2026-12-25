<script lang="ts">
  import { get } from '../../lib/api';
  import type { LocalBirds } from '../../lib/api/LocalBirds';
  import type { BirdSearch } from '../../lib/types';
  import BackButton from '../../lib/BackButton.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { addBird, choice, removeBird, unignore } from '../../lib/state.svelte';

  const local = useLoad(() => get<LocalBirds>('/api/birds/local'), { on: ['birds', 'settings', 'detection'] });
  let query = $state('');
  let needle = $derived(query.trim().toLowerCase());
  let search = $state('');
  $effect(() => {
    const next = needle;
    if (next.length < 2) {
      search = '';
      return;
    }
    const timer = setTimeout(() => search = next, 180);
    return () => clearTimeout(timer);
  });

  // Filter the complete local list immediately. Only ask the server about
  // birds outside the area, and never show results for an older search.
  const extra = useLoad(async () => {
    const term = search;
    const hits = term ? await get<BirdSearch>(`/api/birds/search?q=${encodeURIComponent(term)}`) : { matches: [] };
    return { term, birds: hits.matches.filter(b => b.kind === 'off') };
  }, { on: ['birds'] });
  let searching = $derived(needle.length >= 2 && extra.data?.term !== needle && !extra.error);
  let rows = $derived((local.data?.birds ?? []).filter(b =>
    b.com.toLowerCase().includes(needle) || b.sci.toLowerCase().includes(needle)));
  let outside = $derived(extra.data?.term === needle ? extra.data.birds.filter(b =>
    !choice(b.sci).added && !rows.some(row => row.sci === b.sci)) : []);
</script>

<BackButton fallback={['settings']} />
<section class="card pad col">
  <label class="label" for="birdq">Search or add a bird</label>
  <input id="birdq" type="search" placeholder="Type a bird’s name" bind:value={query} autocomplete="off" />
  {#if local.error}
    <div class="empty">{local.error}</div>
  {:else if !local.data}
    <div class="small muted">Loading…</div>
  {:else}
    <div class="small muted" aria-live="polite">
      {#if !local.data.loaded}The list of birds expected here isn’t ready yet.
      {:else if searching}Looking for birds…
      {:else if needle.length === 1}Keep typing to find birds you can add.
      {:else if extra.error && needle}{extra.error}
      {:else if outside.length}Not on your list yet. Tap Add to include it.
      {:else}Birds expected here this week{local.data.place ? ` · ${local.data.place}` : ''}{/if}
    </div>
    <div>
      {#each outside as bird (bird.sci)}
        <div class="row bird">
          <div class="grow">{bird.com}<div class="tiny muted">{bird.status === 'ignored' ? 'Ignored' : 'Not usually here'}</div></div>
          <button class="btn outline" aria-label={`Add ${bird.com}`} onclick={() => addBird(bird)}><Icon name="plus" size={16} />Add</button>
        </div>
      {/each}
      {#each rows as bird (bird.sci)}
        {@const { ignored, added } = choice(bird.sci, { ignored: bird.ignored, added: bird.kind === 'added' })}
        <div class="row bird">
          {#if added}<Icon name="plus" color="var(--amber)" size={16} />{/if}
          <div class="grow">{bird.com}
            <div class="tiny muted">{ignored ? 'Ignored' : added ? 'Added by you' : bird.heard ? 'Heard here' : ''}</div>
          </div>
          {#if ignored}
            <button class="btn outline" aria-label={`Unignore ${bird.com}`} onclick={() => unignore(bird)}>Unignore</button>
          {:else if added}
            <button class="btn" aria-label={`Remove ${bird.com}`} onclick={() => removeBird(bird)}>Remove</button>
          {/if}
        </div>
      {/each}
      {#if !rows.length && !outside.length && !searching && local.data.loaded && !extra.error}
        <div class="empty">{needle ? 'No bird by that name.' : 'No birds on the list yet.'}</div>
      {/if}
    </div>
  {/if}
</section>

<style>
  section { max-width: 760px; gap: 12px; }
  #birdq { min-height: 48px; padding: 0 14px; font-size: 16px; }
  .bird { min-height: 52px; border-top: 1px solid var(--line); font-size: 16px; }
  .btn { min-height: 40px; padding: 0 12px; gap: 6px; font-size: 14px; }
</style>
