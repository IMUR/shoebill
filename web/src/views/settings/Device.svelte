<script>
  import { onMount } from 'svelte';
  import { get, on, bytes } from '../../lib/api';
  import Icon from '../../lib/Icon.svelte';

  let { status, offline } = $props();

  let items = $state([]);
  let error = $state('');
  let details = $state(false);
  let system = $state(null);
  let timer;

  async function load() {
    try {
      items = (await get('/api/activity')).items;
      error = '';
    } catch (e) {
      error = e.message;
    }
  }
  const soon = () => {
    clearTimeout(timer);
    timer = setTimeout(load, 500);
  };
  async function toggleDetails() {
    details = !details;
    if (details) {
      try {
        system = await get('/api/system');
      } catch {
        system = null;
      }
    }
  }

  onMount(() => {
    load();
    const offs = [on('activity', soon), on('detection', soon)];
    return () => {
      offs.forEach((f) => f());
      clearTimeout(timer);
    };
  });

  let headline = $derived(
    offline
      ? 'Cannot reach shoebill'
      : !status
        ? 'Connecting…'
        : status.mode === 'web-only'
          ? 'Showing saved detections'
          : status.listening
            ? 'Listening normally'
            : status.problem || 'Starting up',
  );
  let sub = $derived(
    offline
      ? 'This page will reconnect by itself.'
      : !status
        ? ''
        : status.mode === 'web-only'
          ? 'BirdNET-Pi is doing the listening. This page reads what it saves.'
          : status.listening
            ? `Checks every ${status.pipeline.chunk_seconds} seconds${status.pipeline.last_chunk ? ` · last check ${status.pipeline.last_chunk.slice(11)}` : ''}`
            : 'Nothing is being saved until this clears.',
  );
  let good = $derived(!offline && status && (status.listening || status.mode === 'web-only'));
  const when = (ts) => {
    const today = status?.today;
    return ts.slice(0, 10) === today ? ts.slice(11, 16) : ts.slice(5, 16).replace(' ', ' · ');
  };
  const used = (total, free) => (total ? `${bytes(total - free)} of ${bytes(total)}` : '—');
</script>

<div class="col" style="gap: 16px; max-width: 760px">
  <section class="card pad row" style="gap: 14px">
    <span class="lamp" style:background={good ? 'var(--teal)' : offline ? 'var(--red)' : 'var(--amber)'}></span>
    <div class="grow">
      <div class="title">{headline}</div>
      <div class="small muted">{sub}</div>
    </div>
  </section>

  {#if status?.pipeline?.dropped_chunks}
    <div class="warn small">shoebill fell behind and skipped {status.pipeline.dropped_chunks} stretch{status.pipeline.dropped_chunks === 1 ? '' : 'es'} of audio since it started.</div>
  {/if}

  <section class="card" style="padding: 4px 16px">
    {#if error}<div class="small muted" style="padding: 16px 0">{error}</div>{/if}
    {#if !error && !items.length}<div class="small muted" style="padding: 16px 0">Nothing has happened yet.</div>{/if}
    {#each items as it, i (i)}
      <div class="item">
        <span class="mono small muted when">{when(it.ts)}</span>
        <div class="grow">
          <div>{it.text}</div>
          {#if it.detail}<div class="small muted">{it.detail}</div>{/if}
        </div>
      </div>
    {/each}
  </section>

  <section class="card">
    <button class="row" style="width: 100%; padding: 14px 16px; min-height: 52px; text-align: left" aria-expanded={details} onclick={toggleDetails}>
      <span class="grow title" style="font-size: 15px">Device details</span>
      <span style:transform={details ? 'rotate(180deg)' : ''} style="display: flex"><Icon name="down" color="var(--muted)" /></span>
    </button>
    {#if details}
      <div class="facts">
        {#if system}
          <div><span>Memory in use</span><span class="mono">{used(system.memory.total, system.memory.available)}</span></div>
          <div><span>Swap in use</span><span class="mono">{used(system.memory.swap_total, system.memory.swap_free)}</span></div>
          <div><span>shoebill itself</span><span class="mono">{bytes(system.shoebill_rss)}</span></div>
          <div><span>Storage in use</span><span class="mono">{system.disk ? used(system.disk.total, system.disk.free) : '—'}</span></div>
          <div><span>Temperature</span><span class="mono">{system.temperature_c != null ? system.temperature_c.toFixed(0) + ' °C' : '—'}</span></div>
          <div><span>Load</span><span class="mono">{system.load ?? '—'}</span></div>
        {/if}
        {#if status}
          <div><span>Microphone</span><span class="mono">{status.capture.enabled ? `${status.capture.device} · ${status.capture.ok ? Math.round(status.capture.level_db) + ' dB peak' : 'not running'}` : 'not used'}</span></div>
          <div><span>Bird model</span><span class="mono">{status.worker.enabled ? (status.worker.ok ? status.worker.runtime : 'not running') : 'not used'}</span></div>
          {#if status.worker.peak_mb}<div><span>Bird model memory, peak</span><span class="mono">{Math.round(status.worker.peak_mb)} MB</span></div>{/if}
          <div><span>Last check took</span><span class="mono">{status.worker.last_score_ms ? (status.worker.last_score_ms / 1000).toFixed(1) + ' s' : '—'}</span></div>
          <div><span>Birds expected here</span><span class="mono">{status.local_species || '—'}</span></div>
          <div><span>Detections stored</span><span class="mono">{status.total_detections}</span></div>
          <div><span>Version</span><span class="mono">{status.version} · {status.mode}</span></div>
        {/if}
        {#if system}
          <div class="path"><span>Settings file</span><span class="mono">{system.paths.config}</span></div>
          <div class="path"><span>Detections</span><span class="mono">{system.paths.birds_db}</span></div>
          <div class="path"><span>Clips</span><span class="mono">{system.paths.clips}</span></div>
        {/if}
      </div>
    {/if}
  </section>
</div>

<style>
  .lamp { width: 14px; height: 14px; border-radius: 7px; flex: none; }
  .warn { border: 1px solid var(--amber); color: var(--amber); border-radius: 14px; padding: 12px 14px; }
  .item { display: flex; gap: 12px; padding: 12px 0; border-bottom: 1px solid var(--line); }
  .item:last-child { border-bottom: none; }
  .when { width: 92px; flex: none; padding-top: 2px; }
  .facts { padding: 0 16px 12px; }
  .facts > div { display: flex; justify-content: space-between; gap: 16px; padding: 9px 0; border-top: 1px solid var(--line); font-size: 14px; }
  .facts > div > span:first-child { color: var(--muted); flex: none; }
  .facts .mono { font-size: 13px; text-align: right; overflow-wrap: anywhere; }
</style>
