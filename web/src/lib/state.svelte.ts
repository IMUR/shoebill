// What every screen shares: the device's status, the toast, and each bird's
// choices (favorite, ignored, added, seen, set aside).
//
// A bird's choices can be changed from several places (a row, a card, the
// queue) and on another phone at the same time. So they are kept here, once:
// every change made on this screen and every change the server announces
// lands in `app.choices`, and components read them with `choice()`, falling
// back to what their own list said. Change a favorite on a bird card and the
// star in the species list follows, with no reload and no wiring between them.

import { del, errorText, get, on, post, put, SignInRequired, session, signin as requestSignin, signout as requestSignout } from './api';
import type { BirdChange } from './api/BirdChange';
import type { BirdState } from './api/BirdState';
import type { Detection } from './api/Detection';
import type { Status } from './types';

export interface Bird {
  sci: string;
  com: string;
}

interface Toast {
  text: string;
  undo: (() => Promise<void>) | null;
}

class App {
  status = $state<Status | null>(null);
  /** Why the device cannot be reached; empty when it can. */
  offline = $state('');
  toast = $state<Toast | null>(null);
  /** The newest known choices for each bird touched since the page opened. */
  choices = $state<Record<string, Partial<BirdState>>>({});
  /** True once the device has said this browser must sign in. The whole shell gives way to the sign-in page. */
  signedOut = $state(false);
  /** The owner's name once signed in; null before that or on a device with no passphrase. */
  user = $state<string | null>(null);

  /** The device's own date; fall back to the browser's until status arrives. */
  today = $derived(this.status?.today ?? new Date().toLocaleDateString('en-CA'));
  webOnly = $derived(this.status?.mode === 'web-only');
  /** New birds waiting to be confirmed: the number on Collection. */
  queue = $derived(this.status?.queue ?? 0);
  allOff = $derived(this.status?.mode === 'full' && !this.status.capture.enabled && this.status.sources.length > 0 && this.status.sources.every((s) => !s.enabled));

  /** True when the device should be listening and is not: the `!` on Settings.
   * A minute's grace after start-up, while the bird model loads. Any
   * microphone that is on counts: unheard for a minute, or complaining. */
  alert = $derived.by(() => {
    const s = this.status;
    if (!s || this.offline || s.mode !== 'full' || s.listening || this.allOff) return false;
    const on = s.sources.filter((x) => x.enabled);
    if (on.length === 0) return false;
    const mics = on.some((x) => x.error !== '') || on.every((x) => (x.silent_seconds ?? Infinity) >= 60);
    return mics || s.worker.error !== '' || s.uptime_seconds > 60;
  });

  statusText = $derived(
    this.offline
      ? this.offline
      : !this.status
        ? 'Connecting…'
        : this.status.mode === 'web-only'
          ? 'Showing saved detections'
          : this.allOff
            ? 'Nothing is listening'
          : this.status.listening
            ? 'Listening'
            : this.alert
              ? 'Not listening'
              : this.status.problem || 'Starting',
  );
  statusColor = $derived(
    this.offline || this.alert ? 'var(--red)' : this.status?.listening ? 'var(--teal)' : this.status?.mode === 'web-only' || this.allOff ? 'var(--dim)' : 'var(--amber)',
  );
}

export const app = new App();

// ---- status -----------------------------------------------------------------

export async function refreshStatus() {
  if (app.signedOut) return;
  try {
    app.status = await get<Status>('/api/status');
    app.offline = '';
    document.title = app.status.site;
  } catch (e) {
    // A 401 is not "offline": the device is there, and wants a sign-in.
    if (e instanceof SignInRequired) app.signedOut = true;
    else if (!app.signedOut) app.offline = errorText(e);
  }
}

/** Ask the device who this browser is, before anything else loads. */
export async function checkSession() {
  try {
    const who = await session();
    if (who) {
      app.signedOut = false;
      app.user = who.open ? null : who.user;
    } else {
      app.signedOut = true;
    }
  } catch (e) {
    app.offline = errorText(e);
  }
}

/** Sign in. On success the page starts over as a signed-in browser would. */
export async function signIn(user: string, password: string): Promise<string | null> {
  try {
    await requestSignin(user, password);
    app.signedOut = false;
    app.user = user.trim();
    app.offline = '';
    await startFresh();
    return null;
  } catch (e) {
    return errorText(e);
  }
}

/** Sign this browser out. The sign-in page comes back. */
export async function signOut() {
  try {
    await requestSignout();
  } catch {
    /* the cookie is cleared server-side either way */
  }
  app.user = null;
  app.signedOut = true;
}

/** Load what a fresh page loads: the session, then the status. */
async function startFresh() {
  await checkSession();
  if (!app.signedOut) await refreshStatus();
}

/** Call once at start-up. Returns a function that undoes it. */
export function startApp(): () => void {
  startFresh();
  const timer = setInterval(() => !document.hidden && !app.signedOut && refreshStatus(), 5000);
  const offs = [
    on('settings', refreshStatus),
    on('source', refreshStatus),
    on('birds', (e: { sci?: string; state?: BirdState }) => {
      if (e?.sci && e.state) app.choices[e.sci] = e.state;
      refreshStatus(); // the queue number may have changed
    }),
    on('detection', refreshStatus),
  ];
  return () => {
    clearInterval(timer);
    offs.forEach((off) => off());
  };
}

// ---- the toast ----------------------------------------------------------------

let toastTimer: ReturnType<typeof setTimeout> | undefined;

export function notify(text: string, undo: (() => Promise<void>) | null = null) {
  clearTimeout(toastTimer);
  app.toast = { text, undo };
  toastTimer = setTimeout(() => (app.toast = null), undo ? 5000 : 2800);
}

export async function runUndo() {
  const undo = app.toast?.undo;
  clearTimeout(toastTimer);
  app.toast = null;
  if (!undo) return;
  try {
    await undo();
  } catch (e) {
    notify(errorText(e));
  }
}

// ---- a bird's choices ---------------------------------------------------------

/**
 * A bird's choices as far as they are known: what was last changed or
 * announced, over `base` (whatever the list this bird came from said).
 */
export function choice(sci: string, base: Partial<BirdState> = {}): BirdState {
  return { starred: false, ignored: false, added: false, seen: false, skipped: false, ...base, ...app.choices[sci] };
}

/**
 * Make one change: show `guess` at once, ask the server, then show what the
 * server answered. Offers Undo. If the server says no, the guess is taken back.
 */
async function change(bird: Bird, request: () => Promise<BirdChange>, guess: Partial<BirdState>, say: (r: BirdChange) => string): Promise<boolean> {
  const before = app.choices[bird.sci];
  app.choices[bird.sci] = { ...before, ...guess };
  try {
    const r = await request();
    app.choices[bird.sci] = r.after;
    refreshStatus();
    notify(say(r), async () => {
      const undone = await put<BirdChange>('/api/birds/state', { sci: r.sci, ...r.before });
      app.choices[bird.sci] = undone.after;
      refreshStatus();
    });
    return true;
  } catch (e) {
    if (before) app.choices[bird.sci] = before;
    else delete app.choices[bird.sci];
    notify(errorText(e));
    return false;
  }
}

export const setStarred = (bird: Bird, on: boolean) =>
  change(bird, () => post('/api/birds/star', { sci: bird.sci, on }), { starred: on }, (r) => (r.after.starred ? `Starred ${r.com}` : `Removed ${r.com} from favorites`));

/** Ignoring also removes the star; the server decides, so nothing is guessed but `ignored`. */
export const ignore = (bird: Bird) => change(bird, () => post('/api/birds/ignore', { sci: bird.sci, on: true }), { ignored: true }, (r) => `Ignored ${r.com}`);

/** Un-ignoring a bird that is not expected here also adds it to your birds. */
export const unignore = (bird: Bird) =>
  change(bird, () => post('/api/birds/ignore', { sci: bird.sci, on: false }), { ignored: false }, (r) => (r.after.added && !r.before.added ? `${r.com} added to your birds` : `${r.com} is back`));

export const setSeen = (bird: Bird, on: boolean) =>
  change(bird, () => post('/api/birds/seen', { sci: bird.sci, on }), on ? { seen: true, skipped: false } : { seen: false }, (r) => (r.after.seen ? `${r.com} marked as seen` : `${r.com} marked as not seen`));

/** "Later" in the new-birds queue. */
export const setAside = (bird: Bird) => change(bird, () => post('/api/birds/skip', { sci: bird.sci, on: true }), { skipped: true }, (r) => `${r.com} set aside for later`);

/** Include an unexpected bird without changing whether it's a favorite. */
export const addBird = (bird: Bird) =>
  change(bird, () => post('/api/birds/add', { sci: bird.sci, starred: false }), { added: true, ignored: false }, (r) => `${r.com} added to your birds`);

export const removeBird = (bird: Bird) =>
  change(bird, () => post('/api/birds/add', { sci: bird.sci, on: false }), { added: false }, (r) => `Removed ${r.com} from your added birds`);

/** Delete a saved detection and its recording. This cannot be undone. */
export async function deleteDetection(det: Detection): Promise<boolean> {
  try {
    await del('/api/detections/' + det.id);
    notify('Detection deleted');
    return true;
  } catch (e) {
    notify(errorText(e));
    return false;
  }
}
