<script lang="ts">
  import { errorText, get, put } from '../../lib/api';
  import type { SourceOut } from '../../lib/api/SourceOut';
  import type { SourcesOut } from '../../lib/api/SourcesOut';
  import { useLoad } from '../../lib/load.svelte';
  import { app } from '../../lib/state.svelte';

  const sources = useLoad(() => get<SourcesOut>('/api/sources'), { on: ['source'], every: 5000 });
  let pending = $state<Record<number, boolean>>({});
  let rowErrors = $state<Record<number, string>>({});

  function statusLabel(source: SourceOut): string {
    if (app.webOnly) return 'Showing saved detections';
    if (!source.enabled) return 'Off';
    if (source.ok && source.silent_seconds != null && source.silent_seconds < 5) return 'Listening';
    if (source.error || (source.silent_seconds != null && source.silent_seconds >= 10)) return `Not heard for ${formatDuration(source.silent_seconds)}`;
    return 'Starting';
  }
  function formatDuration(seconds: number | null): string {
    if (seconds == null) return 'a while';
    if (seconds < 60) return `${seconds} seconds`;
    const minutes = Math.floor(seconds / 60);
    if (minutes < 60) return `${minutes} minute${minutes === 1 ? '' : 's'}`;
    const hours = Math.floor(minutes / 60);
    return `${hours} hour${hours === 1 ? '' : 's'}`;
  }

  async function toggle(source: SourceOut) {
    if (app.webOnly || pending[source.id]) return;
    pending[source.id] = true;
    delete rowErrors[source.id];
    try {
      await put<SourceOut>(`/api/sources/${source.id}`, { enabled: !source.enabled });
      await sources.reload();
    } catch (e) {
      rowErrors[source.id] = errorText(e);
    } finally {
      delete pending[source.id];
    }
  }
</script>

<section class="card pad" aria-label="Microphones">
  {#if sources.data?.struggling}
    <div class="dashed warn" role="alert">This device is struggling to keep up.</div>
  {/if}
  {#if sources.error && !sources.data}
    <div class="empty" role="alert">{sources.error}</div>
  {:else if !sources.data}
    <div class="empty">Loading…</div>
  {:else}
    {#each sources.data.sources as source (source.id)}
      <div class="source" aria-busy={!!pending[source.id]}>
        <button
          class="switch"
          role="switch"
          aria-checked={source.enabled}
          aria-label={`Listen with ${source.name}`}
          disabled={app.webOnly || !!pending[source.id]}
          onclick={() => toggle(source)}
        >
          <span class="grow">
            <strong>{source.name}</strong>
            <span class="small" class:muted={!source.error} class:amber={!!source.error}>
              {pending[source.id] ? 'Saving…' : statusLabel(source)}
            </span>
          </span>
          <span class="track" aria-hidden="true"></span>
        </button>
        {#if source.enabled && source.error}
          <p class="small amber detail" role="alert">{source.error}</p>
        {/if}
        {#if rowErrors[source.id]}
          <p class="small amber detail" role="alert">{rowErrors[source.id]}</p>
        {/if}
      </div>
    {/each}
    {#if sources.error}<p class="small amber" role="alert">{sources.error}</p>{/if}
  {/if}
</section>

<style>
  section { max-width: 640px; }
  .source { border-top: 1px solid var(--line); padding: 8px 0; }
  .source:first-child { border-top: 0; }
  .switch { padding: 6px 0; }
  .switch:disabled { opacity: 0.65; }
  .grow > span { display: block; }
  .detail { padding: 0 0 6px; }
  .warn { margin-bottom: 10px; padding: 10px 14px; color: var(--amber); border-color: var(--amber); }
</style>
