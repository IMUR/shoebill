// One spectrogram renderer for both saved clips and the live view, so the two
// always look alike. Everything is drawn in the browser from raw samples.

const STOPS: [number, number, number][] = [
  [13, 20, 23],
  [20, 68, 74],
  [47, 143, 138],
  [232, 176, 74],
  [255, 243, 214],
];

function color(v: number): [number, number, number] {
  v = Math.max(0, Math.min(0.999, v)) * 4;
  const i = Math.floor(v);
  const f = v - i;
  const a = STOPS[i];
  const b = STOPS[i + 1];
  return [a[0] + (b[0] - a[0]) * f, a[1] + (b[1] - a[1]) * f, a[2] + (b[2] - a[2]) * f];
}

const SIZE = 1024;
const hann = new Float32Array(SIZE);
for (let i = 0; i < SIZE; i++) hann[i] = 0.5 - 0.5 * Math.cos((2 * Math.PI * i) / (SIZE - 1));
const rev = new Uint16Array(SIZE);
{
  const bits = Math.log2(SIZE);
  for (let i = 0; i < SIZE; i++) {
    let r = 0;
    for (let b = 0; b < bits; b++) r |= ((i >> b) & 1) << (bits - 1 - b);
    rev[i] = r;
  }
}
const cosT = new Float32Array(SIZE / 2);
const sinT = new Float32Array(SIZE / 2);
for (let i = 0; i < SIZE / 2; i++) {
  cosT[i] = Math.cos((2 * Math.PI * i) / SIZE);
  sinT[i] = Math.sin((2 * Math.PI * i) / SIZE);
}
const re = new Float32Array(SIZE);
const im = new Float32Array(SIZE);

// Loudness of each frequency bin, 0..1, for SIZE samples starting at `offset`.
// Samples are floats in -1..1. Returns SIZE/2 bins from 0 Hz to half the sample rate.
function spectrum(samples: Float32Array, offset: number, out: Float32Array) {
  for (let i = 0; i < SIZE; i++) {
    const s = offset + i < samples.length ? samples[offset + i] : 0;
    re[rev[i]] = s * hann[i];
    im[rev[i]] = 0;
  }
  for (let len = 2; len <= SIZE; len <<= 1) {
    const half = len >> 1;
    const step = SIZE / len;
    for (let i = 0; i < SIZE; i += len) {
      for (let j = 0, k = 0; j < half; j++, k += step) {
        const tr = re[i + j + half] * cosT[k] + im[i + j + half] * sinT[k];
        const ti = im[i + j + half] * cosT[k] - re[i + j + half] * sinT[k];
        re[i + j + half] = re[i + j] - tr;
        im[i + j + half] = im[i + j] - ti;
        re[i + j] += tr;
        im[i + j] += ti;
      }
    }
  }
  for (let i = 0; i < SIZE / 2; i++) {
    const mag = Math.sqrt(re[i] * re[i] + im[i] * im[i]) / (SIZE / 4);
    const db = 20 * Math.log10(mag + 1e-9);
    out[i] = (db + 95) / 70; // -95 dB -> 0, -25 dB -> 1
  }
}

const bins = new Float32Array(SIZE / 2);

// Paint one column at x: `topBin` bins squeezed into the canvas height, low notes at the bottom.
function paintColumn(ctx: CanvasRenderingContext2D, x: number, height: number, topBin: number) {
  const img = ctx.createImageData(1, height);
  for (let y = 0; y < height; y++) {
    const from = Math.floor(((height - 1 - y) / height) * topBin);
    const to = Math.max(from + 1, Math.floor(((height - y) / height) * topBin));
    let v = 0;
    for (let b = from; b < to; b++) v = Math.max(v, bins[b]);
    const c = color(v);
    img.data[y * 4] = c[0];
    img.data[y * 4 + 1] = c[1];
    img.data[y * 4 + 2] = c[2];
    img.data[y * 4 + 3] = 255;
  }
  ctx.putImageData(img, x, 0);
}

export const TOP_HZ = 12000;

// Draw a whole clip across the canvas.
export function drawClip(canvas: HTMLCanvasElement, samples: Float32Array, sampleRate: number) {
  const ctx = canvas.getContext('2d')!;
  const { width, height } = canvas;
  const topBin = Math.min(SIZE / 2, Math.round((TOP_HZ / (sampleRate / 2)) * (SIZE / 2)));
  const span = Math.max(1, samples.length - SIZE);
  for (let x = 0; x < width; x++) {
    spectrum(samples, Math.floor((x / width) * span), bins);
    paintColumn(ctx, x, height, topBin);
  }
}

export function clear(canvas: HTMLCanvasElement) {
  const ctx = canvas.getContext('2d')!;
  ctx.fillStyle = 'rgb(13,20,23)';
  ctx.fillRect(0, 0, canvas.width, canvas.height);
}

export interface Clip {
  samples: Float32Array;
  sampleRate: number;
  seconds: number;
}

// Fetch and decode a clip.
export async function loadClip(url: string): Promise<Clip> {
  const res = await fetch(url);
  if (!res.ok) throw new Error(res.status === 404 ? 'The clip for this detection is missing' : `Could not load the clip (${res.status})`);
  const data = await res.arrayBuffer();
  const Offline: typeof OfflineAudioContext = window.OfflineAudioContext || (window as any).webkitOfflineAudioContext;
  const decoder = new Offline(1, 1, 48000);
  const audio = await decoder.decodeAudioData(data);
  return { samples: audio.getChannelData(0), sampleRate: audio.sampleRate, seconds: audio.duration };
}

// A scrolling spectrogram fed with 16-bit samples as they arrive.
export class LiveSpectrogram {
  canvas: HTMLCanvasElement;
  ctx: CanvasRenderingContext2D;
  rate: number;
  hop: number;
  topBin: number;
  buffer: Float32Array;
  filled: number;

  constructor(canvas: HTMLCanvasElement, sampleRate: number, columnsPerSecond = 30) {
    this.canvas = canvas;
    this.ctx = canvas.getContext('2d')!;
    this.rate = sampleRate;
    this.hop = Math.round(sampleRate / columnsPerSecond);
    this.topBin = Math.min(SIZE / 2, Math.round((TOP_HZ / (sampleRate / 2)) * (SIZE / 2)));
    this.buffer = new Float32Array(SIZE + this.hop * 64);
    this.filled = 0;
    clear(canvas);
  }

  push(int16: Int16Array) {
    let i = 0;
    while (i < int16.length) {
      const room = this.buffer.length - this.filled;
      const take = Math.min(room, int16.length - i);
      for (let k = 0; k < take; k++) this.buffer[this.filled + k] = int16[i + k] / 32768;
      this.filled += take;
      i += take;
      this.drain();
    }
  }

  drain() {
    const { canvas, ctx } = this;
    let offset = 0;
    let columns = 0;
    while (this.filled - offset >= SIZE) {
      columns++;
      offset += this.hop;
    }
    if (!columns) return;
    // shift the picture left, then paint the new columns on the right edge
    ctx.drawImage(canvas, -columns, 0);
    offset = 0;
    for (let c = 0; c < columns; c++) {
      spectrum(this.buffer, offset, bins);
      paintColumn(ctx, canvas.width - columns + c, canvas.height, this.topBin);
      offset += this.hop;
    }
    this.buffer.copyWithin(0, offset, this.filled);
    this.filled -= offset;
  }
}

// Recompute a stored confidence as if it had been scored at another sensitivity.
// Same formula as the server (src/rules.rs).
const slope = (s: number) => Math.max(0.5, Math.min(1 - (s - 1), 1.5));
export function rescore(confidence: number, oldSens: number, newSens: number): number {
  const p = Math.max(1e-6, Math.min(1 - 1e-6, confidence));
  const logit = Math.log(p / (1 - p)) / slope(oldSens);
  return 1 / (1 + Math.exp(-slope(newSens) * logit));
}
