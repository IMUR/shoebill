// Where in the app you are, kept in the address after the `#`, so that the
// browser's own Back button, a reload and a shared link all work.
//
//   #/species            #/species/live        #/species/ignored
//   #/timeline           #/timeline/week       #/timeline/day/2026-12-10
//   #/collection         #/stats               #/settings
//   #/settings/local-birds                     #/settings/device
//   #/bird/Calypte%20anna                      #/detection/1234
//
// `route.parts` is the address split at the slashes. `route.section` is the
// menu item it belongs to; a bird card or a detection page keeps the section
// you opened it from.

export const SECTIONS = ['species', 'timeline', 'collection', 'stats', 'settings'] as const;
export type Section = (typeof SECTIONS)[number];

function parse(hash: string): string[] {
  return hash
    .replace(/^#\/?/, '')
    .split('/')
    .filter(Boolean)
    .map((p) => {
      try {
        return decodeURIComponent(p);
      } catch {
        return p;
      }
    });
}

/** The address for a page: `href('bird', sci)` -> `#/bird/Calypte%20anna`. */
export function href(...parts: (string | number)[]): string {
  return '#/' + parts.map((p) => encodeURIComponent(String(p))).join('/');
}

const isSection = (p: string | undefined): p is Section => (SECTIONS as readonly string[]).includes(p ?? '');

export const route = $state({
  parts: parse(location.hash),
  section: 'species' as Section,
  /** How many pages deep you have gone inside the app; 0 means Back would leave it. */
  depth: 0,
});
if (!route.parts.length) route.parts = ['species'];
if (isSection(route.parts[0])) route.section = route.parts[0];
// Opened straight on a bird card: there is no "where you came from", so it sits under Collection.
else if (route.parts[0] === 'bird') route.section = 'collection';

/** Asked before leaving the current page; return false to stay (unsaved settings). */
let guard: ((to: string[]) => boolean) | null = null;
export function setGuard(fn: ((to: string[]) => boolean) | null) {
  guard = fn;
}

function show(parts: string[], depth: number) {
  route.parts = parts.length ? parts : ['species'];
  route.depth = depth;
  if (isSection(route.parts[0])) route.section = route.parts[0];
}

/** Go to a page, adding it to the browser's history. Returns false if a guard said no. */
export function navigate(...parts: (string | number)[]): boolean {
  const next = parts.map(String);
  if (guard && !guard(next)) return false;
  const depth = route.depth + 1;
  history.pushState({ depth }, '', href(...next));
  show(next, depth);
  return true;
}

/** Change the address without adding to history: for tabs inside a page. */
export function replace(...parts: (string | number)[]) {
  const next = parts.map(String);
  history.replaceState({ depth: route.depth }, '', href(...next));
  show(next, route.depth);
}

/** Go back to where you came from; if you arrived here directly, go to `fallback`. */
export function back(...fallback: (string | number)[]) {
  if (route.depth > 0) history.back();
  else replace(...(fallback.length ? fallback : [route.section]));
}

/** Call once at start-up. Returns a function that undoes it. */
export function startRouter(): () => void {
  const onPop = (e: PopStateEvent) => {
    const next = parse(location.hash);
    if (guard && !guard(next)) {
      // Stay: put the address of the page we are on back on top.
      history.pushState({ depth: route.depth }, '', href(...route.parts));
      return;
    }
    show(next, (e.state as { depth?: number } | null)?.depth ?? 0);
  };
  // Plain links to app pages go through navigate(), so history depth stays right.
  const onClick = (e: MouseEvent) => {
    if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    const a = (e.target as Element | null)?.closest?.('a');
    const target = a?.getAttribute('href');
    if (!a || !target?.startsWith('#/') || a.target === '_blank') return;
    e.preventDefault();
    navigate(...parse(target));
  };
  window.addEventListener('popstate', onPop);
  document.addEventListener('click', onClick);
  return () => {
    window.removeEventListener('popstate', onPop);
    document.removeEventListener('click', onClick);
  };
}
