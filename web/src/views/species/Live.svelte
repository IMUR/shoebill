<script>
  import { onMount } from 'svelte';
  import { get, on, pct } from '../../lib/api';
  import { LiveSpectrogram } from '../../lib/spectro';
  import Icon from '../../lib/Icon.svelte';

  let { status } = $props();

  let canvas = $state();
  let hearing = $state(null);
  let connected = $state(false);
  let listening = $state(false);
  let now = $state(Date.now());
  let socket;
  let spectro;
  let audio;
  let rate = 24000;
  let nextStart = 0;
  let closed = false;
  let retry;

  let webOnly = $derived(status?.mode === 'web-only');

  function connect() {
    if (closed || !canvas) return;
    const scheme = location.protocol === 'https:' ? 'wss' : 'ws';
    socket = new WebSocket(`${scheme}://${location.host}/api/live`);
    socket.binaryType = 'arraybuffer';
    socket.onopen = () => (connected = true);
    socket.onclose = () => {
      connected = false;
      if (!closed) retry = setTimeout(connect, 3000);
    };
    socket.onmessage = (e) => {
      if (typeof e.data === 'string') {
        rate = JSON.parse(e.data).rate;
        // one canvas pixel per CSS pixel, so the picture scrolls at the same speed on every screen
        canvas.width = Math.max(200, Math.round(canvas.clientWidth));
        canvas.height = Math.max(120, Math.round(canvas.clientHeight));
        spectro = new LiveSpectrogram(canvas, rate);
        return;
      }
      const pcm = new Int16Array(e.data);
      spectro?.push(pcm);
      if (listening) play(pcm);
    };
  }

  function play(pcm) {
    const buffer = audio.createBuffer(1, pcm.length, rate);
    const out = buffer.getChannelData(0);
    for (let i = 0; i < pcm.length; i++) out[i] = pcm[i] / 32768;
    const node = audio.createBufferSource();
    node.buffer = buffer;
    node.connect(audio.destination);
    const at = Math.max(audio.currentTime + 0.15, nextStart);
    node.start(at);
    nextStart = at + buffer.duration;
  }

  function toggleListen() {
    if (listening) {
      listening = false;
      audio?.suspend();
      return;
    }
    audio ??= new (window.AudioContext || window.webkitAudioContext)();
    audio.resume();
    nextStart = 0;
    listening = true;
  }

  onMount(() => {
    get('/api/hearing').then((h) => h && (hearing = h)).catch(() => {});
    const off = on('hearing', (h) => (hearing = h));
    const clock = setInterval(() => (now = Date.now()), 250);
    connect();
    return () => {
      closed = true;
      off();
      clearInterval(clock);
      clearTimeout(retry);
      socket?.close();
      audio?.close();
    };
  });

  // The strongest score each bird reached anywhere in the last stretch of audio.
  let candidates = $derived.by(() => {
    if (!hearing) return [];
    const best = new Map();
    for (const slice of hearing.slices) {
      for (const c of slice.top) {
        const seen = best.get(c.sci);
        if (!seen || c.p > seen.p) best.set(c.sci, c);
      }
    }
    return [...best.values()].sort((a, b) => b.p - a.p).slice(0, 4);
  });

  let verdict = $derived.by(() => {
    if (!hearing) return '';
    const top = candidates[0];
    if (hearing.slices.length && hearing.slices.every((s) => s.human)) return 'A voice was heard, so nothing was saved';
    if (!top || top.verdict === 'below') return `Nothing above your ${pct(hearing.cutoff)} cutoff`;
    if (top.verdict === 'kept') return `${top.com}, ${pct(top.p)} · saved`;
    if (top.verdict === 'ignored') return `${top.com}, ${pct(top.p)} · not saved: you ignored this bird`;
    return `${top.com}, ${pct(top.p)} · not saved: not expected here`;
  });

  // How far along the stretch being recorded right now is.
  let waiting = $derived.by(() => {
    if (!hearing) return 0;
    const started = new Date(hearing.ts.replace(' ', 'T')).getTime() + hearing.seconds * 1000;
    return Math.max(0, Math.min(1, (now - started) / (hearing.seconds * 1000)));
  });
</script>

{#if webOnly}
  <div class="empty">
    The live view needs shoebill to own the microphone. Right now it only shows detections saved by BirdNET-Pi.
  </div>
{:else}
  <div class="live">
    <div class="pane">
      <canvas bind:this={canvas} width="358" height="180"></canvas>
      <div class="axis mono" style="top: 8px">12 kHz</div>
      <div class="axis mono" style="bottom: 8px">0</div>
      <div class="badge"><span class="dot" style:background={connected ? 'var(--red)' : 'var(--dim)'}></span>{connected ? 'Live' : 'Connecting…'}</div>
      <button class="listen btn" class:on={listening} aria-pressed={listening} onclick={toggleListen}>
        <Icon name="speaker" size={16} />{listening ? 'Listening' : 'Listen'}
      </button>
    </div>

    <section class="card pad col" style="gap: 12px">
      <div class="row">
        <div class="title grow" style="white-space: nowrap">What it's hearing</div>
        {#if hearing}<div class="tiny muted mono" style="text-align: right">{hearing.ts.slice(11)} · checked in {(hearing.ms / 1000).toFixed(1)} s</div>{/if}
      </div>
      {#if !hearing}
        <div class="small muted">Waiting for the first stretch of audio to be checked{status?.pipeline ? ` (every ${status.pipeline.chunk_seconds} s)` : ''}.</div>
      {:else}
        <div class="tiny muted">The strongest matches in the last {hearing.seconds} seconds. Dim names aren't expected where shoebill is, so they're not saved unless you add them.</div>
        {#each candidates as c (c.sci)}
          <div class="cand" class:off={!c.expected}>
            <div class="row"><span class="grow">{c.com}</span><span class="mono small">{pct(c.p)}</span></div>
            <div class="track">
              <span class="fill" style:width={c.p * 100 + '%'} style:background={c.verdict === 'kept' ? 'var(--amber)' : c.expected ? 'var(--teal)' : 'var(--dim)'}></span>
              <span class="cut" style:left={hearing.cutoff * 100 + '%'}></span>
            </div>
          </div>
        {/each}
        <div class="verdict">{verdict}</div>
        <div>
          <div class="row tiny muted" style="margin-bottom: 4px"><span class="grow">Recording the next {hearing.seconds} seconds</span></div>
          <div class="bar"><span style:width={waiting * 100 + '%'} style="background: var(--teal)"></span></div>
        </div>
        <div class="slices">
          {#each hearing.slices as s (s.start)}
            <div class="slice" title={s.top[0]?.com}>
              <div class="mono tiny muted">{s.time.slice(3)}</div>
              <div class="tiny name" class:kept={s.top[0]?.verdict === 'kept'}>{s.human ? 'voice' : (s.top[0]?.com ?? '—')}</div>
              <div class="mono tiny muted">{s.human || !s.top[0] ? '' : pct(s.top[0].p)}</div>
            </div>
          {/each}
        </div>
      {/if}
    </section>
  </div>
{/if}

<style>
  .live { display: flex; flex-direction: column; gap: 16px; }
  .pane { position: relative; background: #0d1417; border-radius: 18px; overflow: hidden; }
  canvas { display: block; width: 100%; height: 180px; }
  .axis { position: absolute; left: 10px; font-size: 11px; color: var(--soft); text-shadow: 0 0 4px #000; }
  .badge { position: absolute; right: 10px; top: 8px; display: flex; align-items: center; gap: 6px; font-size: 12px; background: #101518cc; padding: 4px 8px; border-radius: 99px; }
  .dot { width: 8px; height: 8px; border-radius: 4px; }
  .listen { position: absolute; right: 10px; bottom: 8px; min-height: 36px; padding: 0 12px; font-size: 13px; background: #101518cc; }
  .cand.off { color: var(--dim); }
  .track { position: relative; height: 10px; background: var(--line); border-radius: 5px; margin-top: 4px; }
  .fill { position: absolute; left: 0; top: 0; bottom: 0; border-radius: 5px; transition: width 0.4s; }
  .cut { position: absolute; top: -3px; bottom: -3px; width: 2px; background: var(--text); }
  .verdict { font-weight: 500; padding: 10px 12px; border-radius: 12px; background: var(--bg); }
  .slices { display: grid; grid-template-columns: repeat(auto-fit, minmax(56px, 1fr)); gap: 6px; }
  .slice { background: var(--bg); border-radius: 10px; padding: 6px 8px; min-width: 0; }
  .name { overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .name.kept { color: var(--amber); }
  @media (min-width: 860px) {
    .live { flex-direction: row; flex-wrap: wrap; align-items: flex-start; gap: 20px; max-width: 1240px; }
    .pane { flex: 2 1 520px; min-width: 0; }
    canvas { height: 340px; }
    .live > section { flex: 1 1 300px; min-width: 0; }
  }
</style>
