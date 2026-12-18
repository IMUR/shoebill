<script>
  import { onMount } from 'svelte';
  import { get, put, pct } from '../../lib/api';
  import { rescore } from '../../lib/spectro';
  import Icon from '../../lib/Icon.svelte';

  // Nothing here reaches the device until Save. `dirty` and `effects` are
  // handed up so the header chip and the leave-page dialog can use them.
  let { dirty = $bindable(0), effects = $bindable([]), notify } = $props();

  let saved = $state(null);
  let work = $state(null);
  let info = $state(null);
  let error = $state('');
  let busy = $state(false);
  let recent = $state([]);
  let expected = $state(null);
  let locating = $state(false);
  let locError = $state('');
  let previewTimer;
  let previewSeq = 0;

  onMount(() => {
    load().catch((e) => (error = e.message));
    get('/api/day')
      .then((d) => (recent = d.detections.slice(0, 12)))
      .catch(() => {});
    return () => clearTimeout(previewTimer);
  });

  async function load() {
    const r = await get('/api/settings');
    adopt(r);
  }
  function adopt(r) {
    saved = r.settings;
    work = { ...r.settings };
    info = r.info;
    expected = r.info.local_species;
  }

  let changed = $derived(saved && work ? Object.keys(saved).filter((k) => saved[k] !== work[k]) : []);
  const has = (list, ...keys) => keys.some((k) => list.includes(k));

  function describe(list) {
    const out = [];
    if (has(list, 'place', 'latitude', 'longitude', 'threshold')) out.push('Rebuild the list of birds expected here');
    if (has(list, 'confidence', 'sensitivity', 'overlap')) out.push('Use the new cutoff from the next check on; past detections stay');
    if (has(list, 'chunk_seconds')) out.push('Change how often it checks; nothing restarts');
    if (has(list, 'clip_format', 'clip_seconds')) out.push('Save new clips in the new format and length');
    if (has(list, 'notify_enabled', 'notify_url', 'notify_favorites_only', 'notify_gap_seconds')) out.push('Change when you are notified');
    if (has(list, 'site_name')) out.push('Rename this device in the UI');
    return out;
  }

  $effect(() => {
    dirty = changed.length;
    effects = describe(changed);
  });

  // Ask the device how many birds it would expect with the place and threshold being edited.
  $effect(() => {
    if (!work || !saved) return;
    const { latitude, longitude, threshold } = work;
    if (latitude === saved.latitude && longitude === saved.longitude && threshold === saved.threshold) {
      expected = info?.local_species ?? null;
      return;
    }
    if (![latitude, longitude, threshold].every(Number.isFinite)) return;
    const mine = ++previewSeq;
    clearTimeout(previewTimer);
    previewTimer = setTimeout(async () => {
      try {
        const r = await get(`/api/location/preview?lat=${latitude}&lon=${longitude}&threshold=${threshold}`);
        if (mine === previewSeq) expected = r.count;
      } catch {
        if (mine === previewSeq) expected = null;
      }
    }, 250);
  });

  function useHere() {
    locError = '';
    locating = true;
    navigator.geolocation.getCurrentPosition(
      (pos) => {
        work.latitude = Math.round(pos.coords.latitude * 10000) / 10000;
        work.longitude = Math.round(pos.coords.longitude * 10000) / 10000;
        if (!work.place.trim() || work.place === saved.place) work.place = 'Current location';
        locating = false;
      },
      (err) => {
        locError = err.code === 1 ? 'Location permission was refused. Allow it for this site in your browser, or type the coordinates.' : 'Could not get a location fix. Type the coordinates instead.';
        locating = false;
      },
      { timeout: 10000 },
    );
  }

  export async function save() {
    if (!changed.length || busy) return true;
    for (const k of ['latitude', 'longitude', 'threshold', 'confidence', 'sensitivity']) {
      if (!Number.isFinite(work[k])) {
        error = 'Fill in every number before saving.';
        notify(error);
        return false;
      }
    }
    busy = true;
    error = '';
    try {
      const r = await put('/api/settings', work);
      adopt(r.saved);
      notify(r.effects.length ? `Saved · ${r.effects[0]}` : 'Saved');
      return true;
    } catch (e) {
      error = e.message;
      notify(e.message);
      return false;
    } finally {
      busy = false;
    }
  }

  export function revert() {
    work = { ...saved };
    error = '';
    locError = '';
  }

  // What the current sliders would do to the detections already saved today.
  let preview = $derived(
    work
      ? recent.map((d) => {
          const p = rescore(d.confidence, d.sens, work.sensitivity);
          return { id: d.id, p, kept: p >= work.confidence };
        })
      : [],
  );
  let keptCount = $derived(preview.filter((p) => p.kept).length);
  // Browsers only offer a location to pages loaded over HTTPS (or from the device itself).
  const canLocate = typeof window !== 'undefined' && window.isSecureContext && !!navigator.geolocation;
  let secureUrl = $derived(info?.https && info.public_url?.startsWith('https://') ? info.public_url : '');
  const CHUNKS = [6, 9, 15, 30];
  const FORMATS = ['wav', 'mp3', 'ogg'];
</script>

{#if !work}
  <div class="empty">{error || 'Loading…'}</div>
{:else}
  <div class="grid">
    {#if info.mode === 'web-only'}
      <div class="banner small">BirdNET-Pi is still doing the listening. Place, detection, checking and clip settings here are saved, but only take effect once shoebill takes over the microphone.</div>
    {/if}
    <section class="card pad col">
      <div class="title">Where {work.site_name || 'shoebill'} is</div>
      <div class="small muted">The place decides which birds are expected. It is only used on the device.</div>
      <label class="col" style="gap: 4px"><span class="label">Place name</span><input type="text" bind:value={work.place} placeholder="Town or postal code, for your own reference" /></label>
      <div class="row">
        <label class="col grow" style="gap: 4px"><span class="label">Latitude</span><input type="number" step="0.0001" min="-90" max="90" bind:value={work.latitude} /></label>
        <label class="col grow" style="gap: 4px"><span class="label">Longitude</span><input type="number" step="0.0001" min="-180" max="180" bind:value={work.longitude} /></label>
      </div>
      {#if canLocate}
        <button class="btn" disabled={locating} onclick={useHere}><Icon name="locate" size={16} />{locating ? 'Locating…' : 'Use current location'}</button>
      {:else if secureUrl}
        <div class="tiny muted">To fill this in from your phone or computer's location, open <a href={secureUrl}>{secureUrl.replace('https://', '')}</a>. Browsers only share a location with secure pages.</div>
      {/if}
      {#if locError}<div class="tiny amber">{locError}</div>{/if}
      <div class="col" style="gap: 2px; margin-top: 6px">
        <div class="row"><span class="grow">How common a bird must be here</span><span class="mono small">{work.threshold.toFixed(2)}</span></div>
        <input type="range" min="0.01" max="0.3" step="0.01" bind:value={work.threshold} aria-label="How common a bird must be here" />
        <div class="small" class:amber={changed.includes('threshold') || changed.includes('latitude') || changed.includes('longitude')}>
          {#if expected != null}<b>{expected}</b> birds would be expected here{info.week ? ` in week ${info.week}` : ''}{:else}The device cannot count the birds right now{/if}
        </div>
        <div class="tiny muted">Lower lets rarer birds through. Anything not expected is still shown under Ignored, where you can add it.</div>
      </div>
    </section>

    <section class="card pad col">
      <div class="title">What counts as a detection</div>
      <div class="col" style="gap: 2px">
        <div class="row"><span class="grow">How sure it must be</span><span class="mono small">{pct(work.confidence)}</span></div>
        <input type="range" min="0.1" max="0.99" step="0.01" bind:value={work.confidence} aria-label="How sure it must be" />
      </div>
      <div class="col" style="gap: 2px">
        <div class="row"><span class="grow">Sensitivity</span><span class="mono small">{work.sensitivity.toFixed(2)}</span></div>
        <input type="range" min="0.5" max="1.5" step="0.05" bind:value={work.sensitivity} aria-label="Sensitivity" />
        <div class="tiny muted">Higher pulls every score toward 50%: faint calls score a little higher, clear ones a little lower.</div>
      </div>
      {#if preview.length}
        <div class="label" style="margin-top: 4px">Your last {preview.length} detections with these settings</div>
        <div class="col" style="gap: 5px">
          {#each preview as p (p.id)}
            <div class="pv"><span style:width={p.p * 100 + '%'} style:background={p.kept ? 'var(--amber)' : '#4a565e'}></span><i style:left={work.confidence * 100 + '%'}></i></div>
          {/each}
        </div>
        <div class="small"><b>{keptCount} of {preview.length}</b> would still be kept. Detections already saved are never removed.</div>
      {:else}
        <div class="small muted">Once there are detections, this shows what these sliders would do to them.</div>
      {/if}
    </section>

    <section class="card pad col">
      <div class="title">How often it checks</div>
      <div class="seg" style="grid-template-columns: repeat(4, minmax(0, 1fr))">
        {#each CHUNKS as c (c)}
          <button class:on={work.chunk_seconds === c} aria-pressed={work.chunk_seconds === c} onclick={() => (work.chunk_seconds = c)}>{c} s</button>
        {/each}
      </div>
      <div class="small muted">Shorter means birds show up sooner and the device works more often. Changing it does not interrupt listening.</div>

      <div class="title" style="margin-top: 8px">Clips</div>
      <div class="seg" style="grid-template-columns: repeat(3, minmax(0, 1fr))">
        {#each FORMATS as f (f)}
          <button class:on={work.clip_format === f} aria-pressed={work.clip_format === f} disabled={f !== 'wav' && !info.ffmpeg} onclick={() => (work.clip_format = f)}>{f}</button>
        {/each}
      </div>
      {#if !info.ffmpeg}<div class="tiny muted">mp3 and ogg need ffmpeg on the device.</div>{/if}
      <div class="col" style="gap: 2px">
        <div class="row"><span class="grow">Clip length</span><span class="mono small">{work.clip_seconds} s</span></div>
        <input type="range" min="3" max="15" step="1" bind:value={work.clip_seconds} aria-label="Clip length in seconds" />
      </div>
    </section>

    <section class="card pad col">
      <div class="title">Notifications</div>
      <button class="switch" role="switch" aria-checked={work.notify_enabled} onclick={() => (work.notify_enabled = !work.notify_enabled)}>
        <span class="track"></span><span>Tell me when a bird is heard</span>
      </button>
      {#if work.notify_enabled}
        <button class="switch" role="switch" aria-checked={work.notify_favorites_only} onclick={() => (work.notify_favorites_only = !work.notify_favorites_only)}>
          <span class="track"></span><span>Only for my favorites</span>
        </button>
        <label class="col" style="gap: 4px"><span class="label">Send to</span><input type="url" bind:value={work.notify_url} placeholder="https://ntfy.sh/your-topic" /></label>
        <div class="tiny muted">An ntfy topic or any webhook address. One message per bird, at most every {Math.round(work.notify_gap_seconds / 60)} minutes.</div>
      {/if}

      <div class="title" style="margin-top: 8px">Name</div>
      <input type="text" bind:value={work.site_name} aria-label="Device name" />
    </section>

    <section class="save">
      {#if error}<div class="small" style="color: var(--red)">{error}</div>{/if}
      {#if changed.length}
        <div class="col" style="gap: 6px">
          <div class="label">Saving will</div>
          {#each effects as e (e)}<div class="row small" style="align-items: flex-start"><span class="amber">●</span><span>{e}</span></div>{/each}
        </div>
      {/if}
      <div class="row">
        <button class="btn" disabled={!changed.length || busy} onclick={revert}>Revert</button>
        <button class="btn primary grow" disabled={!changed.length || busy} onclick={save}>
          {busy ? 'Saving…' : changed.length ? `Save ${changed.length} ${changed.length === 1 ? 'change' : 'changes'}` : 'No changes to save'}
        </button>
      </div>
    </section>
  </div>
{/if}

<style>
  .grid { display: flex; flex-direction: column; gap: 16px; }
  .save { display: flex; flex-direction: column; gap: 12px; }
  .banner { border: 1px solid var(--amber); color: var(--amber); border-radius: 14px; padding: 12px 14px; }
  .pv { position: relative; height: 10px; background: var(--line); border-radius: 5px; }
  .pv span { position: absolute; left: 0; top: 0; bottom: 0; border-radius: 5px; }
  .pv i { position: absolute; top: -3px; bottom: -3px; width: 2px; background: var(--text); }
  b { font-weight: 600; }
  @media (min-width: 860px) {
    .grid { display: grid; grid-template-columns: repeat(2, minmax(0, 1fr)); gap: 20px; max-width: 1040px; align-items: start; }
    .save { grid-column: 1 / -1; max-width: 520px; }
    .banner { grid-column: 1 / -1; }
  }
</style>
