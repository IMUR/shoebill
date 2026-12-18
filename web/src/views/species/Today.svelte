<script>
  import { onMount } from 'svelte';
  import { get, post, put, del, on, pct, niceDate } from '../../lib/api';
  import Icon from '../../lib/Icon.svelte';
  import Detail from '../Detail.svelte';

  let { notify, webOnly = false } = $props();

  let date = $state(null); // null = today
  let day = $state(null);
  let error = $state('');
  let mode = $state('species');
  let favOnly = $state(false);
  let addOpen = $state(false);
  let q = $state('');
  let matches = $state([]);
  let openSp = $state({});
  let openIg = $state({});
  let sel = $state(null);
  let timer;
  let searchTimer;
  let searchSeq = 0;

  async function load() {
    try {
      const d = await get('/api/day' + (date ? `?date=${date}` : ''));
      day = d;
      error = '';
      if (d.is_today) date = null; // follow live updates again
      if (sel && !d.detections.some((x) => x.id === sel.id)) sel = null;
    } catch (e) {
      error = e.message;
    }
  }
  const soon = () => {
    clearTimeout(timer);
    timer = setTimeout(load, 400);
  };

  onMount(() => {
    load();
    const offs = [on('detection', () => !date && soon()), on('rejection', () => !date && soon()), on('birds', soon)];
    // In web-only mode another program writes the detections and nothing announces them, so look again now and then.
    const poll = setInterval(() => webOnly && !date && !document.hidden && load(), 15000);
    return () => {
      clearInterval(poll);
      offs.forEach((f) => f());
      clearTimeout(timer);
      clearTimeout(searchTimer);
    };
  });

  function goto(next) {
    date = next;
    sel = null;
    day = null;
    load();
  }

  // Star, ignore and add apply at once. Each offers Undo, which puts the bird's
  // choices back exactly as they were.
  async function act(request, message) {
    try {
      const r = await request;
      await load();
      notify(message(r), async () => {
        await put('/api/birds/state', { sci: r.sci, ...r.before });
        await load();
      });
    } catch (e) {
      notify(e.message);
    }
  }
  const star = (b) =>
    act(post('/api/birds/star', { sci: b.sci, on: !b.starred }), (r) => (r.after.starred ? `Starred ${r.com}` : `Removed ${r.com} from favorites`));
  const ignore = (b) => {
    if (sel?.sci === b.sci) sel = null;
    return act(post('/api/birds/ignore', { sci: b.sci, on: true }), (r) => `Ignored ${r.com}`);
  };
  const unignore = (b) =>
    act(post('/api/birds/ignore', { sci: b.sci, on: false }), (r) => (r.after.added && !r.before.added ? `${r.com} added to your birds` : `${r.com} is back`));

  async function remove(det) {
    try {
      await del('/api/detections/' + det.id);
      sel = null;
      await load();
      notify('Detection deleted');
    } catch (e) {
      notify(e.message);
    }
  }

  function onQuery() {
    clearTimeout(searchTimer);
    const text = q.trim();
    const mine = ++searchSeq;
    if (text.length < 2) {
      matches = [];
      return;
    }
    searchTimer = setTimeout(async () => {
      try {
        const r = await get('/api/birds/search?q=' + encodeURIComponent(text));
        if (mine === searchSeq) matches = r.matches;
      } catch {
        /* keep the last results */
      }
    }, 180);
  }

  function pick(m) {
    addOpen = false;
    q = '';
    matches = [];
    if (m.status === 'ignored') return unignore(m);
    if (m.status === 'new') return act(post('/api/birds/add', { sci: m.sci }), (r) => `${r.com} added · starred`);
    return act(post('/api/birds/star', { sci: m.sci, on: true }), (r) => `Starred ${r.com}`);
  }

  const tag = (m) =>
    m.status === 'ignored'
      ? 'Ignored · tap to bring back'
      : m.status === 'new'
        ? 'Not usually here'
        : m.starred
          ? 'Already a favorite'
          : m.kind === 'added'
            ? 'Added by you'
            : 'On your area list';

  let species = $derived(day ? (favOnly ? day.species.filter((s) => s.starred) : day.species) : []);
  let typing = $derived(q.trim().length >= 2);
  let suggestions = $derived(typing ? matches : day ? day.ignored.map((i) => ({ ...i, status: 'ignored' })) : []);
  let selBird = $derived(sel && day ? day.species.find((s) => s.sci === sel.sci) : null);
  let modes = $derived([
    ['species', 'Species', day?.species.length ?? '–'],
    ['detections', 'Detections', day?.detections.length ?? '–'],
    ['ignored', 'Ignored', day?.ignored.length ?? '–'],
  ]);
  const note = (sp) =>
    (sp.kind === 'added' ? 'Added by you, not usually seen here' : sp.kind === 'local' ? "On your area's list" : sp.kind === 'off' ? 'Not usually seen here' : 'No area list in use') +
    (sp.count ? ` · best ${pct(sp.best)}` : ' · nothing heard yet');
</script>

<div class="today" class:has-sel={sel}>
  <div class="list">
    {#if day && (!day.is_today || day.prev)}
      <div class="row">
        <button class="btn" disabled={!day.prev} aria-label="Earlier day" onclick={() => goto(day.prev)}><Icon name="left" /></button>
        <div class="grow" style="text-align: center">
          <div class="title">{day.is_today ? 'Today' : niceDate(day.date)}</div>
        </div>
        <button class="btn" disabled={day.is_today} aria-label="Later day" onclick={() => goto(day.next)}><Icon name="right" /></button>
      </div>
    {/if}

    <div class="modes" role="tablist" aria-label="View">
      {#each modes as [id, label, count] (id)}
        <button role="tab" aria-selected={mode === id} class:on={mode === id} onclick={() => (mode = id)}>
          <span class="mono n">{count}</span><span class="small">{label}</span>
        </button>
      {/each}
    </div>

    {#if error}
      <div class="empty">{error}</div>
    {:else if !day}
      <div class="empty">Loading…</div>
    {:else if mode === 'species'}
      <div class="row">
        <button class="btn" class:on={favOnly} aria-pressed={favOnly} onclick={() => (favOnly = !favOnly)}>
          <Icon name="star" filled={favOnly} color="var(--amber)" />Favorites · {day.favorites}
        </button>
        <button class="btn" class:on={addOpen} aria-expanded={addOpen} onclick={() => { addOpen = !addOpen; q = ''; matches = []; }}>
          <Icon name="plus" size={14} color="var(--amber)" />Add a bird
        </button>
      </div>

      {#if addOpen}
        <section class="card pad col" style="gap: 4px">
          <!-- svelte-ignore a11y_autofocus -->
          <input type="search" bind:value={q} oninput={onQuery} placeholder="Type a bird's name" aria-label="Bird name" autofocus />
          <div class="tiny muted" style="padding: 6px 0 2px">
            {#if typing}{suggestions.length ? '' : 'No bird by that name'}{:else}{suggestions.length ? 'Heard but ignored' : "Type a bird's name"}{/if}
          </div>
          {#each suggestions as m (m.sci)}
            <button class="match" onclick={() => pick(m)}>
              <span class="grow">{m.com}</span>
              {#if m.kind === 'local'}<Icon name="pin" size={14} color="var(--teal)" />{/if}
              {#if m.kind === 'added'}<Icon name="plus" size={14} color="var(--amber)" />{/if}
              <span class="tiny muted">{tag(m)}</span>
            </button>
          {/each}
        </section>
      {/if}

      {#if !species.length}
        <div class="empty">{favOnly ? 'No favorites yet. Tap the star on a bird.' : day.is_today ? 'Nothing heard yet today.' : 'Nothing was heard that day.'}</div>
      {/if}
      {#each species as sp (sp.sci)}
        <section class="card">
          <div class="row" style="gap: 0">
            <button class="head grow" aria-expanded={!!openSp[sp.sci]} onclick={() => (openSp[sp.sci] = !openSp[sp.sci])}>
              <div class="grow">
                <div class="title">{sp.com}{#if sp.kind === 'added'}<span class="inl" title="Added by you"><Icon name="plus" size={14} color="var(--amber)" /></span>{/if}</div>
                <div class="small muted"><i>{sp.sci}</i></div>
              </div>
              <div style="text-align: right">
                <div class="mono">{sp.count ? '×' + sp.count : '—'}</div>
                <div class="tiny muted">{sp.last ? sp.last.slice(0, 5) : 'not yet'}</div>
              </div>
              <span class="chev" class:open={openSp[sp.sci]}><Icon name="down" color="var(--muted)" /></span>
            </button>
            <button class="icon-btn" aria-pressed={sp.starred} aria-label={sp.starred ? `Remove ${sp.com} from favorites` : `Add ${sp.com} to favorites`} onclick={() => star(sp)}>
              <Icon name="star" size={22} filled={sp.starred} color={sp.starred ? 'var(--amber)' : 'currentColor'} />
            </button>
            <button class="icon-btn" style="margin-right: 4px" aria-label={`Ignore ${sp.com}`} onclick={() => ignore(sp)}><Icon name="ban" size={22} /></button>
          </div>
          {#if openSp[sp.sci]}
            <div style="padding: 0 16px 8px">
              <div class="tiny amber" style="padding-bottom: 6px">{note(sp)}</div>
              {#each sp.dets as d (d.id)}
                <button class="det" class:picked={sel?.id === d.id} aria-label={`Open detection at ${d.time}`} onclick={() => (sel = d)}>
                  <span class="mono small" style="width: 64px; color: var(--soft)">{d.time}</span>
                  <span class="bar grow"><span style:width={d.confidence * 100 + '%'}></span></span>
                  <span class="mono small" style="width: 40px; text-align: right">{pct(d.confidence)}</span>
                  <Icon name="right" size={16} color="var(--dim)" />
                </button>
              {/each}
            </div>
          {/if}
        </section>
      {/each}
    {:else if mode === 'detections'}
      {#if !day.detections.length}
        <div class="empty">{day.is_today ? 'Nothing heard yet today.' : 'Nothing was heard that day.'}</div>
      {:else}
        <section class="card" style="padding: 4px 16px">
          {#each day.detections as d (d.id)}
            <button class="det tall" class:picked={sel?.id === d.id} aria-label={`Open detection of ${d.com} at ${d.time}`} onclick={() => (sel = d)}>
              <span class="mono small" style="width: 64px; color: var(--soft)">{d.time}</span>
              <div class="grow">
                <div>{d.com}{#if d.starred}<span class="amber"> ★</span>{/if}</div>
                <div class="bar" style="height: 4px; margin-top: 6px"><span style:width={d.confidence * 100 + '%'}></span></div>
              </div>
              <span class="mono small" style="width: 40px; text-align: right">{pct(d.confidence)}</span>
            </button>
          {/each}
        </section>
      {/if}
    {:else}
      <div class="row wrap tiny muted" style="gap: 6px 14px">
        <span class="row" style="gap: 5px"><Icon name="pin" size={14} color="var(--teal)" />on your area list</span>
        <span class="row" style="gap: 5px"><Icon name="plus" size={14} color="var(--amber)" />added by you</span>
        <span>no icon: not usually here</span>
      </div>
      {#if webOnly}
        <div class="tiny muted">BirdNET-Pi is doing the listening and does not record what it drops, so only birds you ignored here are listed. Ignoring hides a bird in this UI; it does not change what BirdNET-Pi saves.</div>
      {/if}
      {#if !day.ignored.length}
        <div class="empty">Nothing is ignored.</div>
      {/if}
      {#each day.ignored as ig (ig.sci)}
        <section class="dashed">
          <button class="head" style="width: 100%; padding-bottom: 6px" aria-expanded={!!openIg[ig.sci]} onclick={() => (openIg[ig.sci] = !openIg[ig.sci])}>
            <div class="grow">
              <div class="title">
                {#if ig.kind === 'local'}<span class="inl lead" title="On your area list"><Icon name="pin" size={14} color="var(--teal)" /></span>{/if}{#if ig.kind === 'added'}<span class="inl lead" title="Added by you"><Icon name="plus" size={14} color="var(--amber)" /></span>{/if}{ig.com}
              </div>
              <div class="small muted">{ig.reason}</div>
            </div>
            <div class="mono">{ig.count ? '×' + ig.count : ''}</div>
            <span class="chev" class:open={openIg[ig.sci]}><Icon name="down" color="var(--muted)" /></span>
          </button>
          <div class="row wrap" style="padding: 4px 16px 14px; gap: 12px">
            <button class="btn outline" onclick={() => unignore(ig)}>Unignore</button>
            {#if ig.kind === 'off'}<span class="tiny amber" style="flex: 1 1 140px">Not usually here. Unignoring adds it to your birds.</span>{/if}
          </div>
          {#if openIg[ig.sci]}
            <div style="padding: 0 16px 14px">
              {#if !ig.hits.length}<div class="small muted" style="padding: 8px 0">Not heard {day.is_today ? 'today' : 'that day'}.</div>{/if}
              {#each ig.hits as h, i (i)}
                <div class="hit"><span class="mono small muted" style="width: 64px">{h.time}</span><span class="grow" style="color: var(--soft)">{pct(h.confidence)} · {h.why}</span></div>
              {/each}
            </div>
          {/if}
        </section>
      {/each}
    {/if}
  </div>

  <div class="detail">
    {#if sel}
      <Detail det={sel} bird={selBird} onclose={() => (sel = null)} onstar={() => selBird && star(selBird)} onignore={() => ignore(selBird ?? sel)} ondelete={() => remove(sel)} />
    {:else}
      <div class="placeholder"><Icon name="wave" size={28} /><div>Pick a detection to see and hear it.</div></div>
    {/if}
  </div>
</div>

<style>
  .today { display: flex; flex-direction: column; gap: 14px; }
  .list { display: flex; flex-direction: column; gap: 10px; min-width: 0; }
  .today.has-sel .list { display: none; }
  .placeholder { display: none; }
  .modes { display: grid; grid-template-columns: repeat(3, minmax(0, 1fr)); gap: 8px; margin-bottom: 4px; }
  .modes button { min-height: 64px; border-radius: 14px; display: flex; flex-direction: column; align-items: flex-start; justify-content: center; gap: 2px; padding: 10px 12px; text-align: left; border: 1px solid transparent; background: var(--card); }
  .modes button.on { border-color: var(--amber); background: var(--amber-bg); color: var(--amber); }
  .modes .n { font-size: 22px; line-height: 1.1; }
  .head { padding: 10px 4px 10px 16px; display: flex; align-items: center; gap: 10px; text-align: left; min-height: 64px; }
  .dashed .head { padding-right: 16px; }
  .chev { display: flex; transition: transform 0.15s; }
  .chev.open { transform: rotate(180deg); }
  .det { width: 100%; padding: 8px 0; display: flex; align-items: center; gap: 12px; text-align: left; min-height: 44px; border-top: 1px solid var(--line); }
  .det.tall { padding: 10px 0; min-height: 52px; border-top: none; border-bottom: 1px solid var(--line); }
  .det.tall:last-child { border-bottom: none; }
  .det.picked { color: var(--amber); }
  .match { width: 100%; border-top: 1px solid var(--line); padding: 8px 0; min-height: 48px; display: flex; align-items: center; gap: 10px; text-align: left; }
  .inl { display: inline-flex; vertical-align: -1px; margin-left: 6px; }
  .inl.lead { margin: 0 6px 0 0; }
  .hit { display: flex; gap: 12px; padding: 10px 0; border-top: 1px solid var(--line); font-size: 14px; }

  @media (min-width: 860px) {
    .today { flex-direction: row; flex-wrap: wrap; gap: 24px; align-items: flex-start; max-width: 1240px; }
    .list, .today.has-sel .list { display: flex; flex: 1 1 360px; }
    .detail { flex: 1.3 1 420px; min-width: 0; position: sticky; top: 0; }
    .placeholder { border: 1px dashed var(--edge); border-radius: 18px; min-height: 320px; display: flex; flex-direction: column; align-items: center; justify-content: center; gap: 8px; color: var(--muted); text-align: center; padding: 24px; }
  }
</style>
