<script lang="ts">
  import { get, on, pct } from '../../lib/api';
  import ConfidenceBar from '../../lib/ConfidenceBar.svelte';
  import Icon from '../../lib/Icon.svelte';
  import { useLoad } from '../../lib/load.svelte';
  import { LiveSpectrogram } from '../../lib/spectro';
  import { notify } from '../../lib/state.svelte';
  import type { Status } from '../../lib/types';

  interface Score {
    sci: string;
    com: string;
    p: number;
    verdict: 'kept' | 'below' | 'ignored' | 'not_local';
  }
  interface Hearing {
    source: number;
    ts: string;
    cutoff: number;
    slices: { human: boolean; top: Score[] }[];
  }

  let { status }: { status: Status } = $props();
  // The microphone this page watches: the first one that is listening, or the
  // built-in one. A source picker arrives with the M5 work.
  const watched = $derived(status.sources.find((s) => s.enabled) ?? status.sources.find((s) => s.id === 1));
  const watchedId = $derived(watched?.id ?? 1);
  const snapshot = useLoad(() => get<Hearing | null>(`/api/hearing?source=${watchedId}`), { on: ['hearing'] });
  let latest = $state<Hearing | null>(null);
  $effect(() => on('hearing', (data: Hearing) => { if (data.source === watchedId) latest = data; }));
  let hearing = $derived(latest && latest.source === watchedId && (!snapshot.data || latest.ts >= snapshot.data.ts) ? latest : snapshot.data);

  // Only the strongest match per bird in the most recent stretch of audio.
  // Slices containing voices are never saved, regardless of the score.
  let candidates = $derived.by(() => {
    const best = new Map<string, Score>();
    for (const slice of hearing?.slices ?? []) {
      if (slice.human) continue;
      for (const c of slice.top) {
        const seen = best.get(c.sci);
        if (!seen || c.p > seen.p) best.set(c.sci, c);
      }
    }
    return [...best.values()].sort((a, b) => b.p - a.p).slice(0, 4);
  });

  function reason(score: Score, cutoff: number) {
    switch (score.verdict) {
      case 'kept': return 'Saved';
      case 'below': return `Below your ${pct(cutoff)} cutoff`;
      case 'ignored': return 'Ignored by you';
      case 'not_local': return 'Not expected here';
    }
  }

  let audio = $state.raw<AudioContext | null>(null);
  let nextStart = 0;
  let hasAudio = $state(false);

  function stop() {
    audio?.close();
    audio = null;
    nextStart = 0;
  }

  async function toggleListen() {
    if (audio) {
      stop();
      return;
    }
    try {
      const Context = window.AudioContext || (window as Window & { webkitAudioContext?: typeof AudioContext }).webkitAudioContext;
      if (!Context) throw new Error('Audio playback unavailable');
      audio = new Context();
      await audio.resume();
    } catch {
      stop();
      notify('Could not play live audio.');
    }
  }

  function play(context: AudioContext, pcm: Int16Array, rate: number) {
    const buffer = context.createBuffer(1, pcm.length, rate);
    const out = buffer.getChannelData(0);
    for (let i = 0; i < pcm.length; i++) out[i] = pcm[i] / 32768;
    const node = context.createBufferSource();
    node.buffer = buffer;
    node.connect(context.destination);
    const at = Math.max(context.currentTime + 0.15, nextStart);
    node.start(at);
    nextStart = at + buffer.duration;
  }

  // The socket belongs to the canvas, not to each refresh of device status.
  // It follows the microphone the page is watching.
  function stream(canvas: HTMLCanvasElement, sourceId: number) {
    let socket: WebSocket;
    let retry: ReturnType<typeof setTimeout>;
    let closed = false;

    function connect() {
      const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
      socket = new WebSocket(`${scheme}://${location.host}/api/live?source=${sourceId}`);
      socket.binaryType = 'arraybuffer';
      let spectro: LiveSpectrogram | undefined;
      socket.onmessage = (e: MessageEvent<string | ArrayBuffer>) => {
        if (closed) return;
        if (typeof e.data === 'string') {
          const { rate } = JSON.parse(e.data) as { rate: number };
          // 450 columns at 30 columns per second on every screen.
          spectro = new LiveSpectrogram(canvas, rate, 30);
        } else if (spectro) {
          const pcm = new Int16Array(e.data);
          hasAudio = true;
          spectro.push(pcm);
          if (audio) play(audio, pcm, spectro.rate);
        }
      };
      socket.onclose = () => {
        hasAudio = false;
        if (!closed) retry = setTimeout(connect, 3000);
      };
    }
    connect();
    return {
      update(next: number) {
        if (next !== sourceId) {
          sourceId = next;
          hasAudio = false;
          socket.close(); // onclose reconnects to the new source
        }
      },
      destroy() {
        closed = true;
        clearTimeout(retry);
        socket.close();
        stop();
      },
    };
  }
</script>

<section class="card pad col live">
  <div class="row">
    <span class="label grow">Live{watched && status.sources.length > 1 ? ` · ${watched.name}` : ''}</span>
    {#if status.live_any}<span class="mono tiny muted">last 15 seconds</span>{/if}
  </div>
  {#if status.live_any}
    <div class="plot">
      <canvas use:stream={watchedId} width="450" height="180" aria-label="Live spectrogram"></canvas>
      {#if !hasAudio}<span class="waiting muted small">Nothing to show.</span>{/if}
      <button class="listen btn" class:on={!!audio} disabled={!hasAudio && !audio} aria-pressed={!!audio} onclick={toggleListen}>
        <Icon name="speaker" size={16} />{audio ? 'Listening' : 'Listen'}
      </button>
    </div>
  {:else}
    <div class="small muted">Live audio is off.</div>
  {/if}
  <div class="row small meter">
    <span class="muted">{watched?.name ?? 'Microphone'}</span>
    <span class="bar grow"><span style:width={watched?.ok ? Math.max(0, Math.min(100, ((watched?.level_db ?? -96) + 60) / 60 * 100)) + '%' : '0%'}></span></span>
    <span class="mono">{watched?.ok ? `${Math.round(watched?.level_db ?? -96)} dB` : '—'}</span>
  </div>
</section>

<section class="card pad col scores">
  <div class="label">What it is hearing</div>
  {#if hearing && candidates.length}
    {#each candidates as c (c.sci)}
      <div class="row score">
        <div class="grow">
          <div>{c.com}</div>
          <div class="tiny muted">{reason(c, hearing.cutoff)}</div>
        </div>
        <div class="row bar-wrap"><ConfidenceBar value={c.p} tone={c.verdict === 'kept' ? 'amber' : 'muted'} /></div>
      </div>
    {/each}
    <p class="tiny muted">Sounds below your cutoff are shown here and not saved.</p>
  {:else if hearing?.slices.some((slice) => slice.human)}
    <p class="small muted">A voice was heard, so nothing was saved.</p>
  {:else}
    <p class="small muted">{snapshot.error || 'Nothing to show.'}</p>
  {/if}
</section>

<style>
  .live, .meter, .score { gap: 12px; }
  .plot { position: relative; background: var(--deep); border-radius: 10px; overflow: hidden; }
  canvas { display: block; width: 100%; height: 180px; }
  .waiting { position: absolute; inset: 0; display: grid; place-items: center; }
  .listen { position: absolute; right: 10px; bottom: 8px; min-height: 36px; padding: 0 12px; font-size: 13px; background: #101518cc; }
  .meter { color: var(--soft); }
  .meter .bar span { background: var(--teal); }
  .scores { gap: 4px; }
  .label { padding-bottom: 6px; }
  .score { padding: 10px 0; border-top: 1px solid var(--line); }
  .bar-wrap { width: 120px; }
  p { padding-top: 6px; }
</style>
