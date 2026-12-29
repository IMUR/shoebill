<script lang="ts">
  import { onMount } from 'svelte';
  import { get, put, pct, errorText } from '../../lib/api';
  import type { Detection } from '../../lib/api/Detection';
  import type { Settings, SettingsResponse } from '../../lib/types';
  import { href } from '../../lib/router.svelte';
  import { app, refreshStatus } from '../../lib/state.svelte';
  import { rescore } from '../../lib/spectro';
  import Field from '../../lib/Field.svelte';
  import Icon from '../../lib/Icon.svelte';

  // The header and leave dialog share this draft. Nothing is applied until Save.
  let { dirty = $bindable(0), effects = $bindable([]), notify }: {
    dirty: number; effects: string[]; notify: (text: string) => void;
  } = $props();
  let saved = $state<Settings | null>(null);
  let work = $state<Settings | null>(null);
  let info = $state<SettingsResponse['info'] | null>(null);
  let error = $state('');
  let busy = $state(false);
  let recent = $state<Detection[]>([]);
  let expected = $state<number | null>(null);
  let locating = $state(false);
  let locError = $state('');
  const canLocate = window.isSecureContext && !!navigator.geolocation;

  function adopt(r: SettingsResponse) {
    saved = r.settings;
    work = { ...r.settings };
    info = r.info;
    expected = r.info.local_species;
  }

  onMount(() => {
    get<SettingsResponse>('/api/settings').then(adopt).catch(e => error = errorText(e));
    get<{ detections: Detection[] }>('/api/day').then(d => recent = d.detections.slice(0, 12)).catch(() => {});
  });

  let changed = $derived.by(() => {
    const a = saved, b = work;
    return a && b ? (Object.keys(a) as (keyof Settings)[]).filter(key => a[key] !== b[key]) : [];
  });
  $effect(() => {
    const has = (...keys: (keyof Settings)[]) => keys.some(k => changed.includes(k));
    const out = [];
    if (has('place', 'latitude', 'longitude', 'threshold')) out.push('Rebuild the list of birds expected here');
    if (has('confidence', 'sensitivity', 'overlap')) out.push('Apply the new cutoff to future detections only');
    if (has('chunk_seconds')) out.push('Change how often the device checks for birds');
    if (has('clip_format', 'clip_seconds')) out.push('Change how new recordings are saved');
    if (has('notify_enabled', 'notify_url', 'notify_favorites_only', 'notify_gap_seconds')) out.push('Change when you are notified');
    if (has('site_name')) out.push('Rename this device');
    dirty = changed.length;
    effects = out;
  });

  // A preview is a read, not a settings change. Discard responses for stale coordinates.
  $effect(() => {
    if (!work || !saved) return;
    const { latitude, longitude, threshold } = work;
    if (latitude === saved.latitude && longitude === saved.longitude && threshold === saved.threshold) {
      expected = app.status?.listening ? app.status.local_species : info?.local_species ?? null;
      return;
    }
    expected = null;
    if (![latitude, longitude, threshold].every(Number.isFinite)) return;
    let cancelled = false;
    const timer = setTimeout(async () => {
      try {
        const r = await get<{ count: number | null }>(`/api/location/preview?lat=${latitude}&lon=${longitude}&threshold=${threshold}`);
        if (!cancelled) expected = r.count;
      } catch { /* The count is optional when the location model is unavailable. */ }
    }, 250);
    return () => { clearTimeout(timer); cancelled = true; };
  });

  function useHere() {
    locError = '';
    locating = true;
    navigator.geolocation.getCurrentPosition(pos => {
      locating = false;
      if (!work || !saved) return;
      work.latitude = Math.round(pos.coords.latitude * 10000) / 10000;
      work.longitude = Math.round(pos.coords.longitude * 10000) / 10000;
      if (!work.place.trim() || work.place === saved.place) work.place = 'Current location';
    }, err => {
      locError = err.code === 1 ? 'Allow location access in your browser or type the coordinates.' : 'Could not find your location. Type the coordinates instead.';
      locating = false;
    }, { timeout: 10000 });
  }

  export async function save(): Promise<boolean> {
    if (!work || busy || locating) return false;
    if (!changed.length) return true;
    if (![work.latitude, work.longitude, work.threshold, work.confidence, work.sensitivity].every(Number.isFinite)) {
      error = 'Fill in every number before saving.';
    } else if (work.notify_enabled && !/^https?:\/\//i.test(work.notify_url.trim())) {
      error = 'Enter an address for notifications starting with https:// or http://.';
    } else error = '';
    if (error) { notify(error); return false; }
    busy = true;
    try {
      const r = await put<{ saved: SettingsResponse; effects: string[] }>('/api/settings', work);
      adopt(r.saved);
      refreshStatus();
      notify(r.effects.length ? `Saved · ${r.effects[0]}` : 'Saved');
      return true;
    } catch (e) {
      error = errorText(e);
      notify(error);
      return false;
    } finally { busy = false; }
  }

  export function revert() {
    if (saved) work = { ...saved };
    locError = error = '';
  }

  let preview = $derived.by(() => {
    const draft = work;
    return draft ? recent.map(d => rescore(d.confidence, d.sens, draft.sensitivity)) : [];
  });
  let kept = $derived(preview.filter(p => p >= (work?.confidence ?? 0)).length);
</script>

{#if app.alert}
  <section class="problem" role="alert">
    <div class="title">The device is not listening</div>
    <div class="small">{app.status?.problem || 'No sound is arriving from the microphone'}. Nothing is being heard or saved.</div>
  </section>
{/if}

{#if !work || !info}
  <div class="empty">{error || 'Loading…'}</div>
{:else}
  <div class="grid" inert={busy}>
    <section class="card pad">
      <h2 class="label">Location</h2>
      <Field label="Place" value={work.place || `${work.latitude ?? '—'}, ${work.longitude ?? '—'}`} />
      <Field label="Birds expected this week" value={expected ?? '—'} />
      {#if canLocate}
        <button class="btn here" disabled={locating} onclick={useHere}><Icon name="pin" color="var(--teal)" />{locating ? 'Locating…' : 'Use current location'}</button>
      {:else if info.https && info.public_url.startsWith('https://')}
        <p class="tiny muted">Open <a href={info.public_url}>{info.public_url}</a> to use your current location.</p>
      {/if}
      {#if locError}<div class="tiny amber">{locError}</div>{/if}
      <details>
        <summary>Edit location</summary>
        <div class="col">
          <label>Place name<input type="text" bind:value={work.place} placeholder="Town or postal code" /></label>
          <div class="row">
            <label class="grow">Latitude<input type="number" step="0.0001" min="-90" max="90" bind:value={work.latitude} /></label>
            <label class="grow">Longitude<input type="number" step="0.0001" min="-180" max="180" bind:value={work.longitude} /></label>
          </div>
          <label>How common a bird must be here · {work.threshold.toFixed(2)}
            <input type="range" min="0.01" max="0.3" step="0.01" bind:value={work.threshold} />
          </label>
          <p class="tiny muted">Lower the number to include rarer birds. Birds outside the list appear under Ignored.</p>
        </div>
      </details>
    </section>
    <section class="card pad">
      <h2 class="label">Bird list</h2>
      <a class="entry" href={href('settings', 'local-birds')}>
        <span class="grow"><strong>Local birds</strong><span class="small muted">View the list or add a bird</span></span>
        <Icon name="right" color="var(--muted)" />
      </a>
    </section>
    <section class="card pad">
      <h2 class="label">Detection</h2>
      <Field label="Save a bird at" value={`${pct(work.confidence)} match or better`} />
      <Field label="Sensitivity" value={work.sensitivity.toFixed(2)} />
      <Field label="Clip length" value={`${work.clip_seconds} seconds`} />
      <details>
        <summary>Edit detection and clips</summary>
        <div class="col">
          <label>How sure it must be · {pct(work.confidence)}<input type="range" min="0.1" max="0.99" step="0.01" bind:value={work.confidence} /></label>
          <label>Sensitivity · {work.sensitivity.toFixed(2)}<input type="range" min="0.5" max="1.5" step="0.05" bind:value={work.sensitivity} /></label>
          {#if preview.length}
            {#each preview as p}
              <div class="bar"><span style:width={`${p * 100}%`} style:background={p >= work.confidence ? 'var(--amber)' : 'var(--edge)'}></span><i style:left={`${work.confidence * 100}%`}></i></div>
            {/each}
            <div class="small muted">{kept} of the last {preview.length} detections today would be kept. Recordings you already have stay saved.</div>
          {/if}
          <div class="small muted">How often it checks</div>
          <div class="seg" style="grid-template-columns: repeat(4, 1fr)">
            {#each [6, 9, 15, 30] as c}
              <button class:on={work.chunk_seconds === c} aria-pressed={work.chunk_seconds === c} onclick={() => work!.chunk_seconds = c}>{c} s</button>
            {/each}
          </div>
          <div class="small muted">Clip format</div>
          <div class="seg" style="grid-template-columns: repeat(3, 1fr)">
            {#each ['wav', 'mp3', 'ogg'] as format}
              <button class:on={work.clip_format === format} aria-pressed={work.clip_format === format} disabled={format !== 'wav' && !info.ffmpeg} onclick={() => work!.clip_format = format}>{format}</button>
            {/each}
          </div>
          <label>Clip length · {work.clip_seconds} seconds<input type="range" min="3" max="15" step="1" bind:value={work.clip_seconds} /></label>
        </div>
      </details>
    </section>
    <section class="card pad">
      <h2 class="label">Notifications</h2>
      <button class="switch" role="switch" aria-checked={work.notify_enabled} onclick={() => work!.notify_enabled = !work!.notify_enabled}>
        <span class="grow">When a bird is heard<span class="small muted">At most once every {Math.round(work.notify_gap_seconds / 60)} minutes per bird</span></span><span class="track"></span>
      </button>
      {#if work.notify_enabled}
        <button class="switch" role="switch" aria-checked={work.notify_favorites_only} onclick={() => work!.notify_favorites_only = !work!.notify_favorites_only}>
          <span class="grow">Only for my favorites</span><span class="track"></span>
        </button>
        <label>Send to<input type="url" bind:value={work.notify_url} placeholder="https://…" /></label>
      {/if}
    </section>
    <section class="card pad">
      <h2 class="label">Device</h2>
      <a class="entry" href={href('settings', 'microphones')}>
        <span class="grow"><strong>Microphones</strong><span class="small muted">This device’s microphone and your birdcalls</span></span>
        <Icon name="right" color="var(--muted)" />
      </a>
      <a class="entry" href={href('settings', 'device')}>
        <span class="grow">Activity and device details<span class="small muted">Microphone, memory, storage and recent events</span></span>
        <Icon name="right" color="var(--muted)" />
      </a>
      <details><summary>Rename device</summary><label>Device name<input type="text" bind:value={work.site_name} /></label></details>
    </section>
  </div>
  {#if dirty || error}
    <section class="card pad col save">
      {#if error}<p role="alert" class="small amber">{error}</p>{/if}
      {#each effects as effect}<div class="small muted">{effect}</div>{/each}
      <div class="row">
        <button class="btn" disabled={busy || locating} onclick={revert}>Revert</button>
        <button class="btn primary grow" disabled={!dirty || busy || locating} onclick={save}>{busy ? 'Saving…' : `Save ${dirty} ${dirty === 1 ? 'change' : 'changes'}`}</button>
      </div>
    </section>
  {/if}
{/if}

<style>
  .grid { display: flex; flex-wrap: wrap; gap: 12px; align-items: start; }
  .grid > section { flex: 1 1 300px; min-width: 0; }
  .label { font-weight: 400; padding-bottom: 8px; }
  .entry, .switch { display: flex; align-items: center; gap: 12px; padding: 6px 0; min-height: 56px; color: var(--text); text-decoration: none; border-top: 1px solid var(--line); }
  .entry:hover, summary:hover { color: var(--amber); }
  .grow span { display: block; }
  .here { width: 100%; margin: 8px 0 2px; }
  label, summary { display: block; font-size: 14px; color: var(--soft); }
  summary { display: list-item; cursor: pointer; color: var(--teal); padding: 12px 0 4px; }
  details[open] summary { margin-bottom: 10px; }
  input { color: var(--text); margin-top: 4px; font-size: 16px; }
  .bar { position: relative; }
  .bar i { position: absolute; top: -2px; bottom: -2px; width: 2px; background: var(--text); }
  .save { position: sticky; bottom: 0; box-shadow: 0 0 18px #0005; max-width: 520px; }
  .problem { border: 1px solid var(--red); background: #2a1a18; border-radius: 18px; padding: 16px; }
  .problem .title { color: #f08a80; }
</style>
