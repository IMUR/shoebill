// Bird photographs, shared by every BirdPhoto on the page. The device keeps
// the picture and its credit; this only remembers what has been shown so a
// bird is asked for once per page, and shows pictures the device announces.
// Nothing here talks to any server but the device.

import { on } from './api';
import { SvelteMap } from 'svelte/reactivity';

// SvelteMap, not $state(new Map()): a bird's entry starts out *missing* and is
// added when its picture arrives, and only SvelteMap tells a reader of a
// missing key when that key appears. ($state on a plain Map does not.)
const shown = new SvelteMap<string, string>();

export const photosUrl = (sci: string) => `/api/birds/photo?sci=${encodeURIComponent(sci)}`;

/** Ask the device for a bird's picture unless this page already has the answer. */
function load(sci: string): Promise<string | null> {
  const known = shown.get(sci);
  if (known !== undefined) return Promise.resolve(known || null);
  return request(sci);
}

/** Fetch a bird's picture from the device now, whatever was asked before. */
function request(sci: string): Promise<string | null> {
  shown.set(sci, shown.get(sci) ?? '');
  return fetch(photosUrl(sci))
    // 202 = lookup started, 204 = none yet: both mean "no picture now", and must
    // not become an object URL (an empty blob renders as a broken image).
    .then((r) => (r.status === 200 ? r.blob() : null))
    .then((b) => {
      const url = b ? URL.createObjectURL(b) : '';
      shown.set(sci, url);
      return url || null;
    })
    .catch(() => null);
}

export const photos = {
  /** The picture shown for this bird: '' while none is known, undefined when not yet asked. */
  get: (sci: string): string | undefined => shown.get(sci),
  /** Ask for it if needed. Resolves to the picture's URL, or null when the device has none. */
  load,
};

// A picture the device has just fetched: fetch it now even if this page already
// asked and was told "none yet" — that earlier answer is what this replaces.
on('photo', (e: { sci?: string }) => {
  if (e?.sci) request(e.sci);
});
