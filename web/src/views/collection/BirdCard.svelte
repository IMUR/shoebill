<!--
  A bird's own page: #/bird/<scientific name>.
  FOUNDATION VERSION: it shows the data and the shared pieces working
  together. Task 6 in docs/UI-PLAN.md gives it its real layout.
-->
<script lang="ts">
  import { get, niceDate, niceWhen } from '../../lib/api';
  import type { BirdCard } from '../../lib/api/BirdCard';
  import BackButton from '../../lib/BackButton.svelte';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import Card from '../../lib/Card.svelte';
  import DetectionRow from '../../lib/DetectionRow.svelte';
  import FavoriteButton from '../../lib/FavoriteButton.svelte';
  import Field from '../../lib/Field.svelte';
  import HeatGrid from '../../lib/HeatGrid.svelte';
  import IgnoreButton from '../../lib/IgnoreButton.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { back } from '../../lib/router.svelte';
  import { app, choice, setSeen } from '../../lib/state.svelte';

  let { sci }: { sci: string } = $props();

  const card = useLoad(() => get<BirdCard>(`/api/birds/card?sci=${encodeURIComponent(sci)}`), { on: ['detection', 'birds'] });
  let state = $derived(choice(sci, card.data?.state));
</script>

<BackButton fallback={['collection']} />

{#if card.error}
  <div class="empty">{card.error}</div>
{:else if !card.data}
  <div class="empty">Loading…</div>
{:else}
  {@const c = card.data}
  <Card>
    <div class="row" style="gap: 14px">
      <BirdPhoto {sci} size={72} grey={!state.seen} square />
      <div class="grow">
        <div style="font-weight: 600; font-size: 22px; line-height: 1.2">{c.com}</div>
        <div class="muted"><i>{c.sci}</i></div>
      </div>
    </div>
    <button class="btn" class:primary={!state.seen} class:outline={state.seen} onclick={() => setSeen(c, !state.seen)}>
      {state.seen ? 'Seen. Tap to undo.' : "I've seen this bird"}
    </button>
    <div class="row wrap">
      <FavoriteButton {sci} com={c.com} starred={c.state.starred} labelled />
      {#if !state.ignored}<IgnoreButton {sci} com={c.com} labelled onignored={() => back('collection')} />{/if}
    </div>
  </Card>

  <Card>
    <Field label="First heard" value={c.first_date ? niceDate(c.first_date) : 'Not yet'} />
    <Field label="Heard" value={`${c.count} ${c.count === 1 ? 'time' : 'times'} on ${c.days} ${c.days === 1 ? 'day' : 'days'}`} />
    <Field label="Last heard" value={c.last ? niceWhen(c.last.date, c.last.time, app.today) : 'Not yet'} />
  </Card>

  {#if c.count}
    <Card label="When it is heard">
      <HeatGrid rows={[{ sci: c.sci, com: c.com, total: c.count, hours: c.hours }]} max={Math.max(...c.hours)} labels={false} />
    </Card>
    <Card label="Newest detections">
      <div>{#each c.recent as det (det.id)}<DetectionRow {det} />{/each}</div>
    </Card>
  {/if}
{/if}
