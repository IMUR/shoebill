<script lang="ts">
  import { onDestroy } from 'svelte';
  import { niceWhen, pct } from '../../lib/api';
  import type { Detection } from '../../lib/api/Detection';
  import BirdPhoto from '../../lib/BirdPhoto.svelte';
  import FavoriteButton from '../../lib/FavoriteButton.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { href } from '../../lib/router.svelte';
  import Spectrogram from '../../lib/Spectrogram.svelte';
  import { app, deleteDetection } from '../../lib/state.svelte';

  let { det, starred, onclose, ondelete = onclose }: {
    det: Detection;
    starred?: boolean;
    onclose?: () => void;
    ondelete?: () => void;
  } = $props();

  let audio: HTMLAudioElement;
  let playing = $state(false);
  let progress = $state(0);
  let seconds = $state(0);
  let clipError = $state('');
  let playError = $state(false);
  let confirming = $state(false);
  let deleting = $state(false);
  let closed = false;

  // Both parents key this view by detection id. Never leave a recording
  // playing (or navigate away on a late delete) after selecting another one.
  onDestroy(() => {
    closed = true;
    audio?.pause();
  });
  $effect(() => {
    if (!playing) return;
    let frame: number;
    function tick() {
      if (audio.duration) progress = audio.currentTime / audio.duration;
      frame = requestAnimationFrame(tick);
    }
    tick();
    return () => cancelAnimationFrame(frame);
  });

  async function toggle() {
    if (!audio.paused) {
      audio.pause();
      return;
    }
    playError = false;
    try {
      await audio.play();
    } catch {
      playError = true;
    }
  }

  async function remove() {
    deleting = true;
    if (await deleteDetection(det) && !closed) ondelete?.();
    deleting = false;
  }
</script>

<section class="card pad col">
  <div class="row heading">
    <BirdPhoto sci={det.sci} size={48} />
    <div class="grow">
      <h2 class="title">{det.com}</h2>
      <i class="small muted">{det.sci}</i>
    </div>
    {#if onclose}
      <button class="icon-btn" aria-label="Close detection" onclick={onclose}><Icon name="close" size={20} /></button>
    {/if}
  </div>
  <div class="mono small when">{niceWhen(det.date, det.time, app.today)} · {pct(det.confidence)}</div>
  {#if det.heard_by?.length}
    <div class="small muted">{det.heard_by.length === 1 ? `Heard by ${det.heard_by[0]}` : `Heard by ${det.heard_by.slice(0, -1).join(', ')} and ${det.heard_by.at(-1)}`}</div>
  {/if}

  <Spectrogram src={det.clip} {progress} bind:seconds bind:error={clipError} />
  <audio bind:this={audio} src={det.clip} preload="none" onplay={() => (playing = true)} onpause={() => (playing = false)} onended={() => (progress = 0)}></audio>
  <div class="row playback">
    <button class="btn primary" disabled={!!clipError} onclick={toggle}>
      <Icon name={playing ? 'pause' : 'play'} filled={!playing} />{playing ? 'Pause' : 'Play'}
    </button>
    {#if playError}
      <span class="small muted" role="alert">Could not play the clip.</span>
    {:else if seconds}
      <span class="mono small muted">{Number(seconds.toFixed(1))} second clip</span>
    {/if}
  </div>

  <div class="row wrap actions">
    {#if starred !== undefined}
      <FavoriteButton sci={det.sci} com={det.com} {starred} labelled />
    {:else}
      <button class="btn" disabled><Icon name="star" />Favorite</button>
    {/if}
    <a class="btn" href={href('bird', det.sci)}>Open bird card <Icon name="right" size={16} /></a>
    {#if !confirming}
      <button class="btn danger" onclick={() => (confirming = true)}>Delete</button>
    {/if}
  </div>
  {#if confirming}
    <div class="row wrap actions">
      <span class="small muted">Delete this detection and its clip?</span>
      <button class="btn" disabled={deleting} onclick={() => (confirming = false)}>Keep</button>
      <button class="btn danger" disabled={deleting} onclick={remove}>Delete</button>
    </div>
  {/if}
</section>

<style>
  section { gap: 14px; }
  .heading, .playback { gap: 12px; }
  .heading .icon-btn { min-height: 44px; color: var(--muted); }
  .when { color: var(--soft); }
  .playback .btn { min-width: 104px; }
  .actions { gap: 8px; }
  .actions a { color: inherit; text-decoration: none; }
  .actions .danger { color: #f08a80; }
</style>
