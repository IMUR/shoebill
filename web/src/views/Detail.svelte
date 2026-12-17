<script>
  import { pct } from '../lib/api.js';
  import { loadClip, drawClip, clear } from '../lib/spectro.js';
  import Icon from '../lib/Icon.svelte';

  let { det, bird, onclose, onstar, onignore, ondelete } = $props();

  let canvas;
  let audio;
  let playing = $state(false);
  let progress = $state(0);
  let seconds = $state(0);
  let clipError = $state('');
  let loading = $state(true);
  let confirming = $state(false);
  let raf;

  // Draw the clip whenever a different detection is shown.
  $effect(() => {
    const url = det.clip;
    let cancelled = false;
    loading = true;
    clipError = '';
    confirming = false;
    stop();
    if (canvas) clear(canvas);
    loadClip(url)
      .then((clip) => {
        if (cancelled) return;
        drawClip(canvas, clip.samples, clip.sampleRate);
        seconds = clip.seconds;
        loading = false;
      })
      .catch((e) => {
        if (cancelled) return;
        clipError = e.message;
        loading = false;
      });
    return () => {
      cancelled = true;
      stop();
    };
  });

  function stop() {
    cancelAnimationFrame(raf);
    if (audio) {
      audio.pause();
      audio.currentTime = 0;
    }
    playing = false;
    progress = 0;
  }

  function tick() {
    if (audio && audio.duration) progress = audio.currentTime / audio.duration;
    if (playing) raf = requestAnimationFrame(tick);
  }

  async function toggle() {
    if (!audio) return;
    if (playing) {
      audio.pause();
      playing = false;
      cancelAnimationFrame(raf);
      return;
    }
    try {
      await audio.play();
      playing = true;
      tick();
    } catch (e) {
      clipError = 'Could not play the clip';
    }
  }

  let kind = $derived(bird?.kind ?? 'off');
  let where = $derived(
    kind === 'local'
      ? "on your area's list, so it is expected here"
      : kind === 'added'
        ? 'not usually here; kept because you added this bird'
        : kind === 'any'
          ? 'no area list is in use, so nothing is filtered by place'
          : 'not on your area list now; it was kept under the choices in force at the time',
  );
</script>

<div class="col" style="gap: 14px">
  <button class="back row muted" onclick={onclose}><Icon name="left" />Back</button>
  <div class="row" style="gap: 4px">
    <div class="grow">
      <div style="font-weight: 600; font-size: 22px">{det.com}</div>
      <div class="mono small muted">{det.time} · confidence {pct(det.confidence)}</div>
    </div>
    {#if bird}
      <button class="icon-btn" aria-pressed={bird.starred} aria-label={bird.starred ? `Remove ${det.com} from favorites` : `Add ${det.com} to favorites`} onclick={onstar}>
        <Icon name="star" size={22} filled={bird.starred} color={bird.starred ? 'var(--amber)' : 'currentColor'} />
      </button>
    {/if}
    <button class="icon-btn" aria-label={`Ignore ${det.com}`} onclick={onignore}><Icon name="ban" size={22} /></button>
  </div>

  <div class="spectro">
    <canvas bind:this={canvas} width="640" height="220"></canvas>
    <div class="axis mono" style="top: 6px">12 kHz</div>
    <div class="axis mono" style="bottom: 6px">0</div>
    {#if seconds}<div class="axis mono" style="bottom: 6px; left: auto; right: 8px">{seconds.toFixed(1)} s</div>{/if}
    {#if playing || progress > 0}<div class="cursor" style:left={progress * 100 + '%'}></div>{/if}
    {#if loading}<div class="over muted small">Drawing…</div>{/if}
    {#if clipError}<div class="over muted small">{clipError}</div>{/if}
  </div>
  <div class="tiny muted">Drawn in your browser from the saved clip, by the same renderer as the Live view.</div>

  <audio bind:this={audio} src={det.clip} preload="none" onended={stop}></audio>
  <button class="btn primary" style="min-height: 48px" disabled={!!clipError} onclick={toggle}>
    <Icon name={playing ? 'pause' : 'play'} filled={!playing} />{playing ? 'Pause clip' : 'Play clip'}
  </button>

  <section class="card pad col">
    <div class="label">Why it was kept</div>
    <div class="row why"><span style="color: var(--teal)">●</span><div><b>Heard</b> — top match among about 6,000 species in a 3-second slice</div></div>
    <div class="row why"><span style="color: var(--teal)">●</span><div><b>Scored {pct(det.confidence)}</b> — above the {pct(det.cutoff)} cutoff in force then (sensitivity {det.sens})</div></div>
    <div class="row why"><span style:color={kind === 'local' ? 'var(--teal)' : 'var(--amber)'}>●</span><div><b>Location</b> — {where}</div></div>
  </section>

  {#if confirming}
    <div class="row">
      <span class="grow small muted">Delete this detection and its clip?</span>
      <button class="btn" onclick={() => (confirming = false)}>Keep</button>
      <button class="btn danger" onclick={ondelete}>Delete</button>
    </div>
  {:else}
    <button class="btn" style="align-self: flex-start; border-color: transparent; padding: 0; color: var(--muted)" onclick={() => (confirming = true)}>
      <Icon name="trash" size={16} />Delete this detection
    </button>
  {/if}
</div>

<style>
  .back { align-self: flex-start; min-height: 44px; gap: 6px; }
  .spectro { position: relative; background: #0d1417; border-radius: 14px; overflow: hidden; }
  canvas { display: block; width: 100%; height: auto; aspect-ratio: 640 / 220; }
  .axis { position: absolute; left: 8px; font-size: 11px; color: var(--soft); text-shadow: 0 0 4px #000; }
  .cursor { position: absolute; top: 0; bottom: 0; width: 2px; background: var(--text); }
  .over { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; text-align: center; padding: 16px; }
  .why { align-items: flex-start; }
  b { font-weight: 600; }
  @media (min-width: 860px) {
    .back { display: none; }
  }
</style>
