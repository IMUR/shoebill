<script>
  import { onMount } from 'svelte';
  import { get, on } from './lib/api.js';
  import Today from './views/Today.svelte';
  import Live from './views/Live.svelte';
  import Settings from './views/Settings.svelte';
  import Activity from './views/Activity.svelte';

  const TABS = [
    ['today', 'Today'],
    ['live', 'Live'],
    ['settings', 'Settings'],
    ['activity', 'Activity'],
  ];

  let tab = $state('today');
  let status = $state(null);
  let offline = $state('');
  let toast = $state(null);
  let dirty = $state(0);
  let effects = $state([]);
  let drop = $state(false);
  let leaveTo = $state(null);
  let settings = $state(null);
  let toastTimer;

  function notify(text, undo = null) {
    clearTimeout(toastTimer);
    toast = { text, undo };
    toastTimer = setTimeout(() => (toast = null), undo ? 5000 : 2800);
  }

  async function runUndo() {
    const undo = toast?.undo;
    toast = null;
    clearTimeout(toastTimer);
    if (!undo) return;
    try {
      await undo();
    } catch (e) {
      notify(e.message);
    }
  }

  async function loadStatus() {
    try {
      status = await get('/api/status');
      offline = '';
      document.title = status.site;
    } catch (e) {
      offline = e.message === 'Failed to fetch' ? 'Cannot reach shoebill' : e.message;
    }
  }

  onMount(() => {
    loadStatus();
    const timer = setInterval(loadStatus, 5000);
    const off = on('settings', loadStatus);
    return () => {
      clearInterval(timer);
      off();
    };
  });

  // Leaving Settings with unsaved changes is the one place a dialog appears.
  function go(next) {
    drop = false;
    if (tab === 'settings' && next !== 'settings' && dirty > 0) {
      leaveTo = next;
      return;
    }
    tab = next;
  }
  async function saveAndGo() {
    const next = leaveTo;
    leaveTo = null;
    if (await settings.save()) tab = next;
  }
  function discardAndGo() {
    settings.revert();
    tab = leaveTo;
    leaveTo = null;
  }
  function beforeUnload(e) {
    if (dirty > 0) {
      e.preventDefault();
      e.returnValue = '';
    }
  }

  let pageTitle = $derived(TABS.find((t) => t[0] === tab)[1]);
  let statusText = $derived(
    offline
      ? offline
      : !status
        ? 'Connecting…'
        : status.mode === 'web-only'
          ? 'Showing saved detections'
          : status.listening
            ? 'Listening'
            : status.problem || 'Starting',
  );
  let statusColor = $derived(offline ? 'var(--red)' : status?.listening ? 'var(--teal)' : status?.mode === 'web-only' ? 'var(--dim)' : 'var(--amber)');
  let place = $derived(status?.place ? status.place.split(',')[0] : '');
  let statusLine = $derived(place && !offline ? `${statusText} · ${place}` : statusText);
  let today = new Date().toLocaleDateString(undefined, { weekday: 'short', day: 'numeric', month: 'short' });
</script>

<svelte:window onbeforeunload={beforeUnload} />

<div class="shell">
  <aside class="side">
    <div class="brand">{status?.site ?? 'shoebill'}</div>
    <div class="state"><span class="dot" style:background={statusColor}></span><span>{statusLine}</span></div>
    <nav aria-label="Sections">
      {#each TABS as [id, label] (id)}
        <button class:on={tab === id} aria-current={tab === id ? 'page' : undefined} onclick={() => go(id)}>{label}</button>
      {/each}
    </nav>
  </aside>

  <div class="main">
    <header class="top">
      <div class="phone-brand">
        <div class="brand">{status?.site ?? 'shoebill'}</div>
        <div class="state"><span class="dot" style:background={statusColor}></span><span>{statusLine}</span></div>
      </div>
      <h1 class="page-title">{pageTitle}</h1>
      <div class="grow"></div>
      {#if dirty > 0 && tab === 'settings'}
        <button class="chip" aria-expanded={drop} onclick={() => (drop = !drop)}>{dirty} unsaved</button>
      {:else}
        <div class="mono tiny muted">{today}</div>
      {/if}
    </header>

    {#if drop && dirty > 0 && tab === 'settings'}
      <div class="drop">
        <div class="label">Saving will</div>
        {#each effects as e (e)}
          <div class="row small" style="align-items: flex-start"><span class="amber">●</span><span>{e}</span></div>
        {/each}
        <div class="row" style="margin-top: 4px">
          <button class="btn grow" onclick={() => { settings.revert(); drop = false; }}>Revert</button>
          <button class="btn primary grow" onclick={async () => { await settings.save(); drop = false; }}>Save</button>
        </div>
      </div>
    {/if}

    <main class="scroll">
      {#if tab === 'today'}
        <Today {notify} webOnly={status?.mode === 'web-only'} />
      {:else if tab === 'live'}
        <Live {status} />
      {:else if tab === 'settings'}
        <Settings bind:this={settings} bind:dirty bind:effects {notify} />
      {:else}
        <Activity {status} {offline} />
      {/if}
    </main>
  </div>

  <nav class="tabs" aria-label="Sections">
    {#each TABS as [id, label] (id)}
      <button class:on={tab === id} aria-current={tab === id ? 'page' : undefined} onclick={() => go(id)}>{label}</button>
    {/each}
  </nav>

  {#if toast}
    <div class="toast" role="status">
      <span>{toast.text}</span>
      {#if toast.undo}<button onclick={runUndo}>Undo</button>{/if}
    </div>
  {/if}

  {#if leaveTo}
    <div class="veil">
      <div class="dialog" role="alertdialog" aria-labelledby="leave-title">
        <div id="leave-title" class="title">Leave without saving?</div>
        <p class="muted small">You have {dirty} unsaved {dirty === 1 ? 'change' : 'changes'}. Nothing has been applied yet.</p>
        <button class="btn primary" onclick={saveAndGo}>Save and continue</button>
        <button class="btn" onclick={discardAndGo}>Discard changes</button>
        <button class="btn" style="border-color: transparent" onclick={() => (leaveTo = null)}>Keep editing</button>
      </div>
    </div>
  {/if}
</div>

<style>
  .shell { height: 100%; display: flex; flex-direction: column; position: relative; }
  .side { display: none; }
  .main { flex: 1; min-height: 0; display: flex; flex-direction: column; position: relative; }
  .top { display: flex; align-items: center; gap: 12px; padding: 14px 16px 10px; }
  .brand { font-weight: 600; font-size: 18px; letter-spacing: -0.01em; }
  .state { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--muted); }
  .dot { width: 8px; height: 8px; border-radius: 4px; flex: none; }
  .page-title { display: none; font-size: 22px; font-weight: 600; }
  .chip { min-height: 32px; padding: 0 12px; border-radius: 99px; background: var(--amber); color: #101518; font-weight: 600; font-size: 13px; }
  .drop { position: absolute; top: 58px; right: 12px; left: 12px; z-index: 5; background: var(--card); border: 1px solid var(--edge); border-radius: 16px; padding: 14px; display: flex; flex-direction: column; gap: 8px; box-shadow: 0 12px 32px #0008; }
  .scroll { flex: 1; overflow-y: auto; padding: 6px 16px 24px; display: flex; flex-direction: column; gap: 16px; }
  .tabs { height: calc(64px + env(safe-area-inset-bottom)); padding-bottom: env(safe-area-inset-bottom); background: var(--deep); border-top: 1px solid var(--line); display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); flex: none; }
  .tabs button { font-size: 13px; color: var(--muted); box-shadow: inset 0 2px 0 transparent; }
  .tabs button.on { color: var(--amber); font-weight: 600; box-shadow: inset 0 2px 0 var(--amber); }
  .toast { position: absolute; left: 50%; bottom: calc(84px + env(safe-area-inset-bottom)); transform: translateX(-50%); background: var(--teal); color: #0b1a1a; font-weight: 500; padding: 0 6px 0 16px; min-height: 44px; border-radius: 99px; font-size: 14px; display: flex; align-items: center; gap: 4px; max-width: calc(100% - 24px); z-index: 20; }
  .toast span { padding-right: 10px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  .toast button { font-weight: 700; text-decoration: underline; min-height: 44px; padding: 0 12px; color: #0b1a1a; }
  .veil { position: absolute; inset: 0; background: #080b0dcc; display: flex; align-items: flex-end; justify-content: center; padding: 16px; z-index: 30; }
  .dialog { width: 100%; max-width: 420px; background: var(--card); border-radius: 20px; padding: 20px; display: flex; flex-direction: column; gap: 10px; }

  @media (min-width: 860px) {
    .shell { flex-direction: row; }
    .side { display: flex; flex-direction: column; gap: 6px; width: 232px; flex: none; background: var(--deep); border-right: 1px solid var(--line); padding: 24px 16px; }
    .side .brand { padding: 0 10px; font-size: 20px; }
    .side .state { padding: 0 10px 18px; font-size: 13px; }
    .side nav { display: flex; flex-direction: column; gap: 4px; }
    .side nav button { min-height: 44px; border-radius: 10px; text-align: left; padding: 0 12px; color: var(--soft); }
    .side nav button.on { background: var(--amber-bg); color: var(--amber); font-weight: 600; }
    .tabs, .phone-brand { display: none; }
    .page-title { display: block; }
    .top { padding: 22px 32px 14px; border-bottom: 1px solid var(--line); }
    .scroll { padding: 24px 32px 48px; gap: 20px; }
    .drop { left: auto; width: 360px; top: 70px; right: 32px; }
    .toast { bottom: 32px; }
    .veil { align-items: center; }
  }
</style>
