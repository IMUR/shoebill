<!--
  Every shared component on one page, with made-up inputs: #/dev
  Only reachable while developing (`npm run dev`); it is not built into the app.
  When you add or change a shared component, show it here.
-->
<script lang="ts">
  import type { Detection } from '../../lib/api/Detection';
  import type { HourRow } from '../../lib/api/HourRow';
  import BackButton from '../../lib/BackButton.svelte';
  import Badge from '../../lib/Badge.svelte';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import Card from '../../lib/Card.svelte';
  import ConfidenceBar from '../../lib/ConfidenceBar.svelte';
  import DetectionRow from '../../lib/DetectionRow.svelte';
  import FavoriteButton from '../../lib/FavoriteButton.svelte';
  import Field from '../../lib/Field.svelte';
  import HeatGrid from '../../lib/HeatGrid.svelte';
  import Icon, { type IconName } from '../../lib/Icon.svelte';
  import IgnoreButton from '../../lib/IgnoreButton.svelte';
  import SortMenu from '../../lib/SortMenu.svelte';
  import Spectrogram from '../../lib/Spectrogram.svelte';
  import { app, choice, notify } from '../../lib/state.svelte';
  import Tabs from '../../lib/Tabs.svelte';

  const ICONS: IconName[] = ['star', 'plus', 'down', 'right', 'left', 'wave', 'play', 'pause', 'trash', 'speaker', 'locate', 'pin', 'ban', 'check', 'close', 'alert', 'eye'];
  const finch = { sci: 'Sayornis nigricans', com: 'Black Phoebe' };
  const owl = { sci: 'Bubo virginianus', com: 'Great Horned Owl' };

  const hours = (busy: number[], n: number) => Array.from({ length: 24 }, (_, h) => (busy.includes(h) ? n - Math.abs(h - busy[0]) % 3 : 0));
  const rows: HourRow[] = [
    { ...finch, total: 31, hours: hours([6, 7, 8, 9, 15, 16], 6) },
    { sci: 'Calypte anna', com: "Anna's Hummingbird", total: 14, hours: hours([8, 9, 10, 14], 4) },
    { ...owl, total: 5, hours: hours([0, 1, 22, 23], 2) },
  ];
  const det = (id: number, date: string, time: string, confidence: number): Detection => ({
    id, date, time, ...finch, confidence, cutoff: 0.7, sens: 1.25, file: 'x.wav', clip: '/clips/none.wav', heard_by: ['This device\u2019s microphone'],
  });

  let tab = $state('activity');
  let sort = $state('recent');
  let picked = $state<{ sci: string; hour: number } | null>(null);
  let selected = $state<Detection | null>(null);
</script>

<h2>Shared components</h2>
<p class="muted small">Favorite and Ignore here really change the made-up birds; use Undo.</p>

<Card label="Icon">
  <div class="row wrap">{#each ICONS as name (name)}<span class="col" style="align-items: center; gap: 2px"><Icon {name} size={22} /><span class="tiny muted">{name}</span></span>{/each}</div>
</Card>

<Card label="Badge">
  <div class="row"><Badge value={2} label="2 new birds to confirm" /><Badge value={12} label="12 new birds to confirm" /><Badge value="!" tone="red" label="The device is not listening" /></div>
</Card>

<Card label="Tabs">
  <Tabs label="Example" value={tab} onchange={(id) => (tab = id)} tabs={[{ id: 'activity', label: 'Activity', count: 17 }, { id: 'live', label: 'Live' }, { id: 'ignored', label: 'Ignored', count: 4 }]} />
  <div class="small muted">picked: {tab}</div>
</Card>

<Card label="SortMenu">
  <div class="row"><SortMenu label="Sort" value={sort} onchange={(id) => (sort = id)} options={[{ id: 'recent', label: 'Recent' }, { id: 'most', label: 'Most heard' }, { id: 'az', label: 'A to Z' }]} /><span class="small muted">picked: {sort}</span></div>
</Card>

<Card label="BirdPhoto">
  <div class="row wrap">
    <BirdPhoto sci={finch.sci} size={34} /><BirdPhoto sci={owl.sci} size={40} /><BirdPhoto sci="Calypte anna" size={56} square /><BirdPhoto sci="Catharus guttatus" size={56} square grey />
  </div>
</Card>

<Card label="FavoriteButton and IgnoreButton">
  <div class="row"><span class="grow">{finch.com} (favorite: {choice(finch.sci).starred ? 'yes' : 'no'})</span><FavoriteButton {...finch} /><IgnoreButton {...finch} /></div>
  <div class="row wrap"><FavoriteButton {...finch} labelled /><IgnoreButton {...owl} labelled /></div>
  <div class="small muted">The two stars are the same bird: tapping one changes both.</div>
</Card>

<Card label="ConfidenceBar">
  <div class="row"><ConfidenceBar value={0.93} /></div>
  <div class="row"><ConfidenceBar value={0.31} tone="muted" /></div>
</Card>

<Card label="DetectionRow">
  <div>
    <DetectionRow det={det(1, app.today, '07:45:10', 0.93)} />
    <DetectionRow det={det(2, '2026-12-10', '16:05:09', 0.74)} onpick={(d) => (selected = d)} selected={selected?.id === 2} />
  </div>
  <div class="small muted">The first is a link to its page; the second calls back (picked: {selected?.id ?? 'none'}).</div>
</Card>

<Card label="HeatGrid">
  <HeatGrid {rows} max={6} onpick={(row, hour) => (picked = { sci: row.sci, hour })} {picked} />
  <div class="small muted">picked: {picked ? `${picked.sci} at ${picked.hour}` : 'none'}</div>
  <HeatGrid rows={[rows[0]]} max={6} labels={false} />
</Card>

<Card label="Field">
  <Field label="First heard" value="Thu, 19 Oct" />
  <Field label="Heard" value="942 times on 58 days" />
  <Field label="With something inside"><Badge value={3} label="three" /></Field>
</Card>

<Card label="Spectrogram">
  <Spectrogram src="/clips/none.wav" />
  <div class="small muted">With no recording at that address it says so. A real one is on any detection page.</div>
</Card>

<Card label="Toast and BackButton">
  <div class="row wrap">
    <button class="btn" onclick={() => notify('Something happened')}>Show a toast</button>
    <button class="btn" onclick={() => notify('Something you can undo', async () => notify('Undone'))}>Show a toast with Undo</button>
    <BackButton fallback={['species']} />
  </div>
</Card>

<style>
  h2 { font-size: 20px; }
</style>
