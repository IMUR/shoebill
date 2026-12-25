<script lang="ts">
  import { niceWhen } from '../../lib/api';
  import type { IgnoredRow } from '../../lib/api/IgnoredRow';
  import Icon from '../../lib/Icon.svelte';
  import { app, unignore } from '../../lib/state.svelte';

  let { birds }: { birds: IgnoredRow[] } = $props();
</script>

<div class="legend row wrap tiny muted">
  <span><Icon name="pin" size={14} color="var(--teal)" />on your area list</span>
  <span><Icon name="plus" size={14} color="var(--amber)" />added by you</span>
  <span>no icon: not usually here</span>
</div>
{#each birds as bird (bird.sci)}
  <section class="dashed col">
    <div class="bird row">
      {#if bird.kind === 'local'}
        <span class="row" role="img" aria-label="On your area list"><Icon name="pin" size={16} color="var(--teal)" /></span>
      {:else if bird.kind === 'added'}
        <span class="row" role="img" aria-label="Added by you"><Icon name="plus" size={16} color="var(--amber)" /></span>
      {/if}
      <div class="grow">
        <div class="name">{bird.com}</div>
        <div class="small muted">
          {bird.explicit ? 'Ignored by you' : 'Not expected here'}{#if bird.last} · last heard {niceWhen(bird.last.date, bird.last.time, app.today)}{/if}
        </div>
      </div>
      <span class="mono" title="Times heard but not saved in the last 30 days">×{bird.count}</span>
    </div>
    <div class="row wrap actions">
      <button class="btn outline" aria-label={`Unignore ${bird.com}`} onclick={() => unignore(bird)}>Unignore</button>
      {#if bird.kind === 'off'}<span class="tiny amber">Unignoring adds it to your birds.</span>{/if}
    </div>
  </section>
{:else}
  <div class="empty">Nothing is ignored.</div>
{/each}

<style>
  .legend { gap: 6px 14px; }
  .legend span { display: flex; align-items: center; gap: 5px; }
  section { padding: 12px 16px 14px; }
  .bird { gap: 8px; }
  .name { font-size: 16px; font-weight: 600; }
  .actions { gap: 12px; }
  .actions span { flex: 1 1 140px; }
</style>
