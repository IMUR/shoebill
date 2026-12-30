<script lang="ts">
  import { bytes, get, niceWhen } from '../../lib/api';
  import type { Activity, DeviceInfo, Status } from '../../lib/types';
  import { useLoad } from '../../lib/load.svelte';
  import { app } from '../../lib/state.svelte';
  import Field from '../../lib/Field.svelte';

  let { status, offline }: { status: Status | null; offline: string } = $props();
  const log = useLoad(() => get<Activity>('/api/activity'), { on: ['activity', 'detection'] });
  const info = useLoad(() => get<DeviceInfo>('/api/system'), { every: 30000 });
  let system = $derived(info.data);
  // The device's own microphone: the first one that is listening, or the
  // built-in one (SB-51).
  let mic = $derived(status ? (status.sources.find((s) => s.enabled) ?? status.sources.find((s) => s.id === 1)) : undefined);
  let level = $derived(mic?.ok ? Math.round(mic.level_db) : null);
  function used(total: number | null, free: number | null) {
    return total && free != null ? `${bytes(total - free)} of ${bytes(total)}` : '—';
  }
</script>

{#if offline || app.alert}
  <div class="dashed warn" role="alert">{offline || status?.problem || 'Not listening'}</div>
{/if}
{#if status?.pipeline.dropped_chunks}
  {@const n = status.pipeline.dropped_chunks}
  <div class="dashed warn">The device skipped {n} {n === 1 ? 'stretch' : 'stretches'} of audio since it started.</div>
{/if}

<div class="panels">
  <section class="card pad">
    <h2 class="label">Device details</h2>
    {#if mic}
      <div class="row meter">
        <span class="muted">{mic.name}</span>
        <span class="bar grow"><span style:width={`${level == null ? 0 : Math.max(0, Math.min(100, (level + 60) / 60 * 100))}%`}></span></span>
        <span class="mono">{level == null ? '—' : `${level} dB`}</span>
      </div>
    {/if}
    {#if system}
      <Field label="Memory in use" value={used(system.memory.total, system.memory.available)} />
      {#if system.disk}<Field label="Storage in use" value={used(system.disk.total, system.disk.free)} />{/if}
      {#if system.temperature_c != null}<Field label="Temperature" value={`${Math.round(system.temperature_c)} °C`} />{/if}
    {:else if info.error}<p class="small muted">{info.error}</p>{/if}
    {#if status}
      <Field label="Birds expected here" value={status.local_species} />
      <Field label="Detections saved" value={status.total_detections.toLocaleString()} />
      {#if status.worker.enabled}
        <Field label="Checking every" value={`${status.pipeline.chunk_seconds} seconds`} />
        <Field label="Last check took" value={status.worker.last_score_ms ? `${(status.worker.last_score_ms / 1000).toFixed(1)} seconds` : '—'} />
        {#if status.worker.peak_mb}<Field label="Bird model memory, peak" value={`${Math.round(status.worker.peak_mb)} MB`} />{/if}
      {/if}
      <Field label="Version" value={status.version} />
    {/if}
    {#if system}
      <details>
        <summary>More details</summary>
        <Field label="Swap in use" value={used(system.memory.swap_total, system.memory.swap_free)} />
        <Field label="App memory" value={bytes(system.shoebill_rss)} />
        <Field label="Load" value={system.load?.toFixed(2) ?? '—'} />
        {#if status?.mode === 'full'}<Field label="Checks skipped" value={status.pipeline.dropped_chunks} />{/if}
      </details>
    {/if}
  </section>
  <section class="card pad">
    <h2 class="label">Recent events</h2>
    {#if log.error}<p class="small muted">{log.error}</p>{/if}
    {#if log.data && !log.data.items.length}<p class="small muted">Nothing has happened yet.</p>{/if}
    {#each log.data?.items ?? [] as it}
      <div class="event">
        <time class="mono tiny muted" datetime={it.ts.replace(' ', 'T')}>{niceWhen(it.ts.slice(0, 10), it.ts.slice(11), app.today)}</time>
        <div>{it.text}</div>
        {#if it.detail}<div class="small muted">{it.detail}</div>{/if}
      </div>
    {/each}
  </section>
</div>

<style>
  .panels { display: flex; flex-wrap: wrap; gap: 12px; align-items: start; }
  section { flex: 1 1 300px; min-width: 0; overflow-wrap: anywhere; }
  h2 { padding-bottom: 8px; font-weight: 400; }
  .warn { padding: 12px 16px; color: var(--amber); border-color: var(--amber); }
  .event, .meter { padding: 10px 0; border-top: 1px solid var(--line); }
  .meter { font-size: 14px; }
  .bar > span { background: var(--teal); }
  time { display: block; padding-bottom: 3px; }
  summary { padding: 12px 0 4px; font-size: 14px; color: var(--teal); cursor: pointer; }
</style>
