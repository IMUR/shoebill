// Thin wrappers over the shoebill JSON API, and the one shared event stream.
//
// The types of the answers are in ./api/ (written by `cargo test`, never by
// hand) and ./types.ts (hand-written, for the calls that are not typed on the
// server yet).

/** The device wants a sign-in first. The shared store shows the sign-in page. */
export class SignInRequired extends Error {
  constructor() {
    super('Sign in to continue');
  }
}

/** Seconds to wait before trying the sign-in again; thrown by `signin`. */
export class SignInWait extends Error {
  constructor(public readonly seconds: number) {
    super(`Too many tries. Wait ${seconds} s.`);
  }
}

async function call<T>(path: string, options: RequestInit = {}): Promise<T> {
  const res = await fetch(path, { headers: { 'content-type': 'application/json' }, ...options });
  if (res.status === 401) throw new SignInRequired();
  if (!res.ok) {
    let message = `Request failed (${res.status})`;
    try {
      message = (await res.json()).error || message;
    } catch {
      /* not JSON */
    }
    throw new Error(message);
  }
  return res.json() as Promise<T>;
}

export interface Session {
  /** True when the device has no passphrase: anyone may use it. */
  open: boolean;
  /** The owner's name once signed in. */
  user: string | null;
}

/** Who this browser is to the device, or null when it is not signed in. */
export async function session(): Promise<Session | null> {
  const res = await fetch('/api/session');
  if (res.status === 401) return null;
  if (!res.ok) throw new Error(`Request failed (${res.status})`);
  return res.json();
}

/** Exchange the name and passphrase for a session. The cookie is set by the device. */
export async function signin(user: string, password: string): Promise<void> {
  const res = await fetch('/api/signin', { method: 'POST', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ user, password }) });
  if (res.status === 429) throw new SignInWait(Number(res.headers.get('retry-after') || 1));
  if (!res.ok) throw new Error('Name or passphrase is wrong');
}

export async function signout(): Promise<void> {
  await fetch('/api/signout', { method: 'POST' });
}

/** Change the owner's name and, when `password` is not empty, the passphrase. */
export async function changeCredentials(user: string, current: string, password: string): Promise<void> {
  const res = await fetch('/api/credentials', { method: 'PUT', headers: { 'content-type': 'application/json' }, body: JSON.stringify({ user, current, password }) });
  if (!res.ok) {
    let message = 'Could not save';
    try {
      message = (await res.json()).error || message;
    } catch {
      /* not JSON */
    }
    throw new Error(message);
  }
}

export const get = <T = any>(path: string) => call<T>(path);
export const post = <T = any>(path: string, body: unknown) => call<T>(path, { method: 'POST', body: JSON.stringify(body) });
export const put = <T = any>(path: string, body: unknown) => call<T>(path, { method: 'PUT', body: JSON.stringify(body) });
export const del = <T = any>(path: string) => call<T>(path, { method: 'DELETE' });

/** What a failed request should say to the reader. */
export function errorText(e: unknown): string {
  const message = e instanceof Error ? e.message : String(e);
  return message === 'Failed to fetch' || message === 'Load failed' ? 'Cannot reach shoebill' : message;
}

/**
 * Things the server announces as they happen:
 *  - `detection`: a bird was saved
 *  - `rejection`: a bird was heard and not saved
 *  - `birds`: a bird's choices changed (here or on another screen), a
 *    detection was deleted, or the local list was rebuilt
 *  - `settings`: settings were saved
 *  - `source`: a microphone was turned on or off
 *  - `activity`: a line was added to the device log
 *  - `hearing`: the scores for the stretch of audio just checked
 *  - `photo`: a bird photograph and its credit are now available locally
 */
export type ServerEvent = 'detection' | 'rejection' | 'birds' | 'settings' | 'source' | 'activity' | 'hearing' | 'photo';

let source: EventSource | null = null;
const listeners = new Map<string, Set<(data: any) => void>>();

/** Listen for one kind of announcement. Returns a function that stops listening. */
export function on(type: ServerEvent, fn: (data: any) => void): () => void {
  if (!source) source = new EventSource('/api/events');
  let set = listeners.get(type);
  if (!set) {
    set = new Set();
    listeners.set(type, set);
    source.addEventListener(type, (e) => {
      let data: unknown = null;
      try {
        data = JSON.parse((e as MessageEvent).data);
      } catch {
        return;
      }
      for (const f of listeners.get(type) ?? []) f(data);
    });
  }
  set.add(fn);
  return () => {
    listeners.get(type)?.delete(fn);
  };
}

// ---- wording numbers, dates and times -------------------------------------

/** 0.873 -> "87%". */
export const pct = (p: number) => Math.round(p * 100) + '%';

function parseDate(iso: string): Date {
  const [y, m, d] = iso.split('-').map(Number);
  return new Date(y, m - 1, d);
}

/** "2026-12-17" -> "Thu, 17 Dec" (in the browser's own style). */
export function niceDate(iso: string): string {
  return parseDate(iso).toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' });
}

/** "2026-12-17" -> "17 Dec". */
export function shortDate(iso: string): string {
  return parseDate(iso).toLocaleDateString(undefined, { day: 'numeric', month: 'short' });
}

/** "16:05:09" -> "4:05 pm" (or "16:05" where the browser's style is 24-hour). */
export function niceTime(time: string): string {
  const [h, m] = time.split(':').map(Number);
  if (!Number.isFinite(h) || !Number.isFinite(m)) return time;
  return new Date(2000, 0, 1, h, m).toLocaleTimeString(undefined, { hour: 'numeric', minute: '2-digit' }).toLowerCase();
}

/** 0..23 -> "4 pm". */
export function hourLabel(hour: number): string {
  return new Date(2000, 0, 1, hour).toLocaleTimeString(undefined, { hour: 'numeric' }).toLowerCase();
}

/** Whole days from `iso` to `today` (both "YYYY-MM-DD"); 0 is today, 1 yesterday. */
export function daysAgo(iso: string, today: string): number {
  return Math.round((parseDate(today).getTime() - parseDate(iso).getTime()) / 86_400_000);
}

/**
 * When something was last heard, as short as it can be said:
 * a time today, "Yesterday", a weekday within the last week, else a date.
 */
export function lastHeard(date: string, time: string, today: string): string {
  const ago = daysAgo(date, today);
  if (ago <= 0) return niceTime(time);
  if (ago === 1) return 'Yesterday';
  if (ago < 7) return parseDate(date).toLocaleDateString(undefined, { weekday: 'short' });
  return shortDate(date);
}

/** A date and time in full: "Today, 4:05 pm", "Yesterday, 9:12 am", "12 Dec, 7:30 am". */
export function niceWhen(date: string, time: string, today: string): string {
  const ago = daysAgo(date, today);
  const day = ago <= 0 ? 'Today' : ago === 1 ? 'Yesterday' : shortDate(date);
  return `${day}, ${niceTime(time)}`;
}

export function bytes(n: number | null | undefined): string {
  if (n == null) return '—';
  const units = ['B', 'KB', 'MB', 'GB', 'TB'];
  let i = 0;
  while (n >= 1024 && i < units.length - 1) {
    n /= 1024;
    i++;
  }
  return (n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1)) + ' ' + units[i];
}
