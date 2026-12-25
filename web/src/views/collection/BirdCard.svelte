<script lang="ts">
  import { get, hourLabel, niceDate, niceWhen, pct } from '../../lib/api';
  import type { BirdCard } from '../../lib/api/BirdCard';
  import BackButton from '../../lib/BackButton.svelte';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import Card from '../../lib/Card.svelte';
  import FavoriteButton from '../../lib/FavoriteButton.svelte';
  import HeatGrid from '../../lib/HeatGrid.svelte';
  import Icon from '../../lib/Icon.svelte';
  import IgnoreButton from '../../lib/IgnoreButton.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { href } from '../../lib/router.svelte';
  import { photos, photosUrl } from '../../lib/photos.svelte';
  import { app, choice, setSeen, unignore } from '../../lib/state.svelte';
  import { birdTint } from '../../lib/tint';

  let { sci }: { sci: string } = $props();

  const card = useLoad(() => get<BirdCard>(`/api/birds/card?sci=${encodeURIComponent(sci)}`), { on: ['detection', 'birds'] });
  let choices = $derived(choice(sci, card.data?.state));
  // The photographer's credit goes with the picture, so it is read when the picture is.
  type Credit = { author: string; license: string; source: string; license_url: string };
  let credit = $state<Credit | null>(null);
  let shown = $derived(photos.get(sci));
  $effect(() => {
    credit = null;
    if (shown) fetch(photosUrl(sci) + '&credit=1').then((r) => (r.ok ? r.json() : null)).then((c: Credit | null) => (credit = c), () => {});
  });

  function usualHours(hours: number[]) {
    const max = Math.max(...hours);
    const peak = hours.indexOf(max);
    if (max < 2 || peak !== hours.lastIndexOf(max)) return '';
    return `Most often heard here between ${hourLabel(peak)} and ${hourLabel((peak + 1) % 24)}.`;
  }
</script>

<BackButton fallback={['collection']} />

{#if card.error}
  <div class="empty" role="alert">
    <p>{card.error === 'no such bird' ? 'We couldn’t find this bird.' : card.error}</p>
    <button class="btn" onclick={card.reload}>Try again</button>
  </div>
{:else if !card.data}
  <div class="empty" role="status">Loading bird card…</div>
{:else}
  {@const c = card.data}
  {@const about = usualHours(c.hours)}
  <!--
    Phone: photo and names side by side, then the buttons, then the two cards
    (You and this bird first). Desktop (860px and up): a 320px column of photo and
    buttons on the left, and to its right the names and the two cards in the
    other order (About first). The DOM is written once, in the phone's order;
    the desktop layout is CSS grid with explicit areas.
  -->
  <div class="card-layout">
    <div class="rail">
      <div class="photo" class:seen={choices.seen} style:--tint={birdTint(sci)}>
        <BirdPhoto {sci} grey={!choices.seen} fill />
      </div>

      <div class="actions">
        {#if choices.ignored}
          <!-- Ignoring takes Ignore's own slot, so the row keeps its shape. -->
          <button class="btn" onclick={() => unignore(c)}><Icon name="ban" size={18} />Unignore</button>
          <span class="btn-spacer" aria-hidden="true"></span>
        {:else}
          <FavoriteButton {sci} com={c.com} starred={c.state.starred} labelled />
          <IgnoreButton {sci} com={c.com} labelled />
        {/if}
        <button class="btn seen" class:on={choices.seen} aria-pressed={choices.seen} onclick={() => setSeen(c, !choices.seen)}>
          <Icon name="check" size={18} />Seen
        </button>
      </div>
    </div>

    <div class="stack">
      <div class="names">
        <h2>{c.com}</h2>
        <i class="muted">{sci}</i>
      </div>

      <Card label="You and this bird" class="you">
      {#if c.count}
        <dl>
          <div><dt>First heard</dt><dd>{c.first_date ? niceDate(c.first_date) : '—'}</dd></div>
          <div>
            <dt>Heard</dt>
            <dd>{c.count.toLocaleString()} {c.count === 1 ? 'time' : 'times'} on {c.days.toLocaleString()} {c.days === 1 ? 'day' : 'days'}</dd>
          </div>
          <div><dt>Best match</dt><dd>{c.best ? pct(c.best.confidence) : '—'}</dd></div>
          <div><dt>Last heard</dt><dd>{c.last ? niceWhen(c.last.date, c.last.time, app.today) : '—'}</dd></div>
        </dl>
        <div class="hours">
          <span class="muted">Usual hours</span>
          <HeatGrid rows={[{ sci, com: c.com, total: c.count, hours: c.hours }]} max={Math.max(...c.hours)} labels={false} />
        </div>
        {#if c.best}
          <a class="recording row" href={href('detection', c.best.id)}>
            <span class="grow small">
              <span class="muted">Best recording</span>
              <span class="mono">{niceWhen(c.best.date, c.best.time, app.today)} · {pct(c.best.confidence)}</span>
            </span>
            <Icon name="right" color="var(--muted)" />
          </a>
        {:else}
          <p class="muted">No recording available.</p>
        {/if}
      {:else}
        <p class="muted">No saved detections yet.</p>
        <p class="small muted">This bird will appear in your collection when you hear it.</p>
      {/if}
    </Card>

    <Card label="About this bird" class="about-card">
      {#if about}<p class="about">{about}</p>{/if}
      {#if credit}
        <p class="credit">
          Photo by {credit.author} · <a href={credit.license_url} target="_blank" rel="noreferrer">{credit.license}</a> ·
          <a href={credit.source} target="_blank" rel="noreferrer">Wikimedia Commons</a>
        </p>
      {/if}
      <div class="links row wrap">
        <a href={`https://www.allaboutbirds.org/news/?s=${encodeURIComponent(c.com)}`} target="_blank" rel="noreferrer">All About Birds</a>
        <a href={`https://en.wikipedia.org/wiki/Special:Search?search=${encodeURIComponent(sci)}`} target="_blank" rel="noreferrer">Wikipedia</a>
        <a href="https://ebird.org/explore" target="_blank" rel="noreferrer">eBird</a>
      </div>
    </Card>
    </div>
  </div>
{/if}

<style>
  .empty .btn { margin-top: 12px; }

  /* ---- phone: one column, 12px apart -------------------------------------- */
  /* The two groups are transparent to the grid on a phone, so the photo, the
     names, the buttons and the two cards are laid out as direct grid items. */
  .rail, .stack { display: contents; }
  .card-layout { display: grid; grid-template-columns: 112px minmax(0, 1fr); column-gap: 14px; row-gap: 12px; align-items: start; min-width: 0; }

  .photo { grid-column: 1; grid-row: 1; width: 112px; height: 112px; border-radius: 18px; overflow: hidden; display: grid; place-items: center; border: 1px dashed var(--edge); background: #141b20; }
  .photo.seen { border: 1px solid var(--tint); background: color-mix(in srgb, var(--tint) 18%, transparent); }

  /* Row 1: names to the right of the photo, vertically centred. */
  .names { grid-column: 2; grid-row: 1; align-self: center; min-width: 0; overflow-wrap: anywhere; }
  h2 { font-size: 24px; font-weight: 600; }

  /* Row 2: three equal buttons, at least 44px tall, 8px apart. */
  .actions { grid-column: 1 / -1; display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; }
  .actions :global(.btn) { min-height: 44px; padding: 0 4px; min-width: 0; }
  .seen { font-weight: 600; }
  /* Off: the same as the other two. On: amber border and text on a dark amber ground. */
  .seen.on { border-color: var(--amber); background: var(--amber-bg); color: var(--amber); }
  /* Fills Ignore's place when the bird is ignored, so the row keeps three tracks. */
  .btn-spacer { visibility: hidden; }

  /* Rows 3 and 4: the cards span both columns (phone order: You and this bird
     first). They are matched through .stack, their real parent: display:contents
     only lifts them into the grid, it does not change the DOM. */
  .stack > :global(.you), .stack > :global(.about-card) { grid-column: 1 / -1; }

  .about { color: var(--soft); }
  .credit { color: var(--muted); font-size: 12px; line-height: 1.5; margin-top: -6px; overflow-wrap: anywhere; }
  .credit a { color: var(--soft); }
  .links { gap: 6px 16px; font-size: 14px; }
  .links a { display: inline-flex; align-items: center; min-height: 44px; }

  dl { margin: 0; display: grid; gap: 4px; }
  dl div { display: flex; gap: 12px; padding: 9px 0; border-top: 1px solid var(--line); }
  dt { color: var(--muted); flex: none; }
  dd { text-align: right; margin: 0; flex: 1; }
  .hours { display: flex; flex-direction: column; gap: 6px; border-top: 1px solid var(--line); padding-top: 10px; margin-top: -6px; }
  .recording { color: var(--text); text-decoration: none; gap: 12px; min-height: 52px; padding-top: 8px; border-top: 1px solid var(--line); }
  .recording .mono { display: block; }
  .recording:hover .mono { color: var(--amber); }

  /* ---- desktop: a 320px rail on the left, the reading on the right -------- */
  @media (min-width: 860px) {
    .card-layout { grid-template-columns: 320px minmax(0, 720px); column-gap: 16px; justify-content: center; width: 100%; row-gap: 0; }
    /* The two groups become real columns, each stacked with its own gaps. */
    .rail { display: flex; flex-direction: column; gap: 12px; grid-column: 1; grid-row: 1; }
    .stack { display: flex; flex-direction: column; gap: 12px; grid-column: 2; grid-row: 1; min-width: 0; }
    .photo { grid-column: auto; grid-row: auto; width: 320px; height: 320px; }
    .actions { grid-column: auto; }
    .names { grid-column: auto; grid-row: auto; align-self: auto; }
    /* Reading order on a wide screen: names, About, You and this bird. */
    .stack > :global(.you), .stack > :global(.about-card) { grid-column: auto; }
    .stack > :global(.about-card) { order: 1; }
    .stack > :global(.you) { order: 2; }
  }
</style>
