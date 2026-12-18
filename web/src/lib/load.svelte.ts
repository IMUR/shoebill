// One way for every screen to get its data.
//
//   const stats = useLoad(() => get<Stats>(`/api/stats?days=${days}`), { on: ['detection', 'birds'] });
//   {#if stats.error} ... {:else if !stats.data} Loading ... {:else} use stats.data {/if}
//
// - It asks again whenever something the function reads changes (`days` above).
// - It asks again, a moment later, when the server announces one of the `on`
//   events, and when you come back to the tab.
// - While it asks again the old data stays on screen, so nothing flickers.
// - Call it while the component is being set up, like any `$effect`.

import { errorText, on, type ServerEvent } from './api';

export interface Loaded<T> {
  readonly data: T | null;
  readonly error: string;
  /** True only while there is nothing to show yet. */
  readonly loading: boolean;
  reload(): Promise<void>;
}

export function useLoad<T>(fetcher: () => Promise<T>, options: { on?: ServerEvent[]; every?: number } = {}): Loaded<T> {
  let data = $state<T | null>(null);
  let error = $state('');
  let loading = $state(true);
  let seq = 0;
  let timer: ReturnType<typeof setTimeout> | undefined;

  async function run(request: Promise<T>) {
    const mine = ++seq;
    try {
      const result = await request;
      if (mine !== seq) return; // a newer request has been made since
      data = result;
      error = '';
    } catch (e) {
      if (mine !== seq) return;
      error = errorText(e);
    } finally {
      if (mine === seq) loading = false;
    }
  }

  const reload = () => run(fetcher());
  const soon = () => {
    clearTimeout(timer);
    timer = setTimeout(reload, 400);
  };

  // Runs now, and again whenever a value read inside fetcher() changes.
  $effect(() => {
    run(fetcher());
  });

  $effect(() => {
    const offs = (options.on ?? []).map((name) => on(name, soon));
    const poll = options.every ? setInterval(() => !document.hidden && reload(), options.every) : undefined;
    const visible = () => !document.hidden && soon();
    document.addEventListener('visibilitychange', visible);
    return () => {
      offs.forEach((off) => off());
      clearInterval(poll);
      clearTimeout(timer);
      document.removeEventListener('visibilitychange', visible);
      seq++; // drop any answer still on its way
    };
  });

  return {
    get data() {
      return data;
    },
    get error() {
      return error;
    },
    get loading() {
      return loading;
    },
    reload,
  };
}
