<!--
  The picture of a saved recording: time across, pitch up (0 to 12 kHz).
  Drawn in the browser from the recording itself, by the same code as Live.

  - `src`: the recording's address (a detection's `clip`).
  - `progress`: 0 to 1, draws the play cursor.
  - `seconds` and `error` are handed back (bind them) once the clip is read.
-->
<script lang="ts">
  import { errorText } from './api';
  import { clear, drawClip, loadClip } from './spectro';

  let { src, progress = 0, seconds = $bindable(0), error = $bindable('') }: { src: string; progress?: number; seconds?: number; error?: string } = $props();

  let canvas: HTMLCanvasElement;
  let loading = $state(true);

  $effect(() => {
    const url = src;
    let cancelled = false;
    loading = true;
    error = '';
    seconds = 0;
    clear(canvas);
    loadClip(url)
      .then((clip) => {
        if (cancelled) return;
        drawClip(canvas, clip.samples, clip.sampleRate);
        seconds = clip.seconds;
        loading = false;
      })
      .catch((e) => {
        if (cancelled) return;
        error = errorText(e);
        loading = false;
      });
    return () => {
      cancelled = true;
    };
  });
</script>

<div class="spectro">
  <canvas bind:this={canvas} width="640" height="220"></canvas>
  <div class="axis mono" style="top: 6px">12 kHz</div>
  <div class="axis mono" style="bottom: 6px">0</div>
  {#if seconds}<div class="axis mono" style="bottom: 6px; left: auto; right: 8px">{seconds.toFixed(1)} s</div>{/if}
  {#if progress > 0}<div class="cursor" style:left={progress * 100 + '%'}></div>{/if}
  {#if loading}<div class="over muted small">Drawing…</div>{/if}
  {#if error}<div class="over muted small">{error}</div>{/if}
</div>

<style>
  .spectro { position: relative; border-radius: 14px; overflow: hidden; background: rgb(13, 20, 23); }
  canvas { display: block; width: 100%; height: 180px; }
  .axis { position: absolute; left: 8px; font-size: 11px; color: #e9eef0cc; text-shadow: 0 1px 2px #000; pointer-events: none; }
  .cursor { position: absolute; top: 0; bottom: 0; width: 2px; background: #fff; }
  .over { position: absolute; inset: 0; display: flex; align-items: center; justify-content: center; }
</style>
