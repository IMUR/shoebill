<script lang="ts">
  // The frame around every screen: the menu (a bar along the bottom on a
  // phone, a column on the left on a wider screen), the header, the toast,
  // and the choice of which screen to show for the current address.
  import { onMount } from 'svelte';
  import { niceDate } from './lib/api';
  import BackButton from './lib/BackButton.svelte';
  import Badge from './lib/Badge.svelte';
  import Toast from './lib/Toast.svelte';
  import { href, navigate, route, setGuard, startRouter, type Section } from './lib/router.svelte';
  import { app, notify, startApp } from './lib/state.svelte';
  import DetectionPage from './views/DetectionPage.svelte';
  import BirdCard from './views/collection/BirdCard.svelte';
  import Collection from './views/collection/Collection.svelte';
  import Device from './views/settings/Device.svelte';
  import LocalBirds from './views/settings/LocalBirds.svelte';
  import Microphones from './views/settings/Microphones.svelte';
  import Settings from './views/settings/Settings.svelte';
  import Signin from './views/Signin.svelte';
  import Species from './views/species/Species.svelte';
  import Stats from './views/stats/Stats.svelte';
  import Timeline from './views/timeline/Timeline.svelte';

  const MENU: [Section, string][] = [
    ['species', 'Species'],
    ['timeline', 'Timeline'],
    ['collection', 'Collection'],
    ['stats', 'Stats'],
    ['settings', 'Settings'],
  ];

  // Settings is the one screen with unsaved work. These three are handed up
  // from it so the header and the leave dialog can use them.
  let settings = $state<{ save: () => Promise<boolean>; revert: () => void } | null>(null);
  let dirty = $state(0);
  let effects = $state<string[]>([]);
  let drop = $state(false);
  let leaveTo = $state<string[] | null>(null);

  let page = $derived(route.parts[0]);
  let sub = $derived(route.parts[1] ?? '');
  let onSettingsForm = $derived(page === 'settings' && !sub);

  // Loaded only while developing: a page showing every shared component.
  const gallery = import.meta.env.DEV ? import('./views/dev/Gallery.svelte') : null;

  let pageTitle = $derived(
    page === 'bird'
      ? 'Bird card'
      : page === 'detection'
        ? 'Detection'
        : page === 'settings' && sub === 'local-birds'
          ? 'Local birds'
          : page === 'settings' && sub === 'microphones'
            ? 'Microphones'
            : page === 'settings' && sub === 'device'
              ? 'Device'
              : (MENU.find((m) => m[0] === route.section)?.[1] ?? ''),
  );
  let place = $derived(app.status?.place ? app.status.place.split(',')[0] : '');
  let statusLine = $derived(place && !app.offline ? `${app.statusText} · ${place}` : app.statusText);
  let today = $derived(niceDate(app.today));
  let scroll: HTMLElement;
  // All pages share the same scroll container. Open a new page at the top.
  $effect(() => {
    route.parts;
    scroll.scrollTop = 0;
  });

  onMount(() => {
    const stopRouter = startRouter();
    const stopApp = startApp();
    return () => {
      stopRouter();
      stopApp();
    };
  });

  // Leaving Settings with unsaved changes is the one place a dialog appears.
  $effect(() => {
    if (onSettingsForm && dirty > 0) {
      setGuard((to) => {
        if (to[0] === 'settings' && !to[1]) return true;
        drop = false;
        leaveTo = to;
        return false;
      });
      return () => setGuard(null);
    }
  });
  async function saveAndGo() {
    const next = leaveTo;
    leaveTo = null;
    if (next && (await settings?.save())) {
      setGuard(null);
      navigate(...next);
    }
  }
  function discardAndGo() {
    const next = leaveTo;
    leaveTo = null;
    settings?.revert();
    setGuard(null);
    if (next) navigate(...next);
  }
  function beforeUnload(e: BeforeUnloadEvent) {
    if (onSettingsForm && dirty > 0) e.preventDefault();
  }
</script>

<svelte:window onbeforeunload={beforeUnload} />

{#snippet menu()}
  {#each MENU as [id, label] (id)}
    <a href={href(id)} class:on={route.section === id} aria-current={route.section === id ? 'page' : undefined}>
      <span class="item">
        {label}
        {#if id === 'collection' && app.queue > 0}
          <span class="mark"><Badge value={app.queue} label={app.queue === 1 ? '1 new bird to confirm' : `${app.queue} new birds to confirm`} /></span>
        {/if}
        {#if id === 'settings' && app.alert}
          <span class="mark"><Badge value="!" tone="red" label="The device is not listening" /></span>
        {/if}
      </span>
    </a>
  {/each}
{/snippet}

{#snippet state()}
  <div class="brand">{app.status?.site ?? 'shoebill'}</div>
  <div class="state"><span class="dot" style:background={app.statusColor}></span><span class="status-text">{statusLine}</span></div>
{/snippet}

{#if app.signedOut}
  <!-- Not signed in: nothing of the shell is shown, so nothing else can be reached. -->
  <Signin />
{:else}
<div class="shell">
  <aside class="side">
    {@render state()}
    <nav aria-label="Sections">{@render menu()}</nav>
  </aside>

  <div class="main">
    <header class="top">
      <div class="phone-brand">{@render state()}</div>
      <h1 class="page-title">{pageTitle}</h1>
      <div class="grow"></div>
      {#if dirty > 0 && onSettingsForm}
        <button class="chip" aria-expanded={drop} onclick={() => (drop = !drop)}>{dirty} unsaved</button>
      {:else}
        <div class="mono tiny muted">{today}</div>
      {/if}
    </header>

    {#if drop && dirty > 0 && onSettingsForm}
      <div class="drop">
        <div class="label">Saving will</div>
        {#each effects as e (e)}
          <div class="row small" style="align-items: flex-start"><span class="amber">●</span><span>{e}</span></div>
        {/each}
        <div class="row" style="margin-top: 4px">
          <button class="btn grow" onclick={() => { settings?.revert(); drop = false; }}>Revert</button>
          <button class="btn primary grow" onclick={async () => { await settings?.save(); drop = false; }}>Save</button>
        </div>
      </div>
    {/if}

    <main class="scroll" bind:this={scroll}>
      {#if page === 'bird' && sub}
        {#key sub}<BirdCard sci={sub} />{/key}
      {:else if page === 'detection' && sub}
        <BackButton fallback={['species']} />
        {#key sub}<DetectionPage id={Number(sub)} />{/key}
      {:else if page === 'timeline'}
        <Timeline />
      {:else if page === 'collection'}
        <Collection />
      {:else if page === 'stats'}
        <Stats />
      {:else if page === 'settings' && sub === 'local-birds'}
        <LocalBirds />
      {:else if page === 'settings' && sub === 'microphones'}
        <BackButton fallback={['settings']} />
        <Microphones />
      {:else if page === 'settings' && sub === 'device'}
        <BackButton fallback={['settings']} />
        <Device status={app.status} offline={app.offline} />
      {:else if page === 'settings'}
        <Settings bind:this={settings} bind:dirty bind:effects {notify} />
      {:else if page === 'dev' && gallery}
        {#await gallery then { default: Gallery }}<Gallery />{/await}
      {:else}
        <Species />
      {/if}
    </main>
  </div>

  <nav class="tabs" aria-label="Sections">{@render menu()}</nav>

  <Toast />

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
{/if}

<style>
  .shell { height: 100%; display: flex; flex-direction: column; position: relative; }
  .side { display: none; }
  .main { flex: 1; min-width: 0; min-height: 0; display: flex; flex-direction: column; position: relative; }
  .top { display: flex; align-items: center; gap: 12px; padding: calc(14px + env(safe-area-inset-top)) 16px 10px; }
  .phone-brand, .side .brand { min-width: 0; overflow: hidden; }
  .brand, .status-text { overflow: hidden; white-space: nowrap; text-overflow: ellipsis; }
  .top > .mono, .chip { flex: none; }
  .brand { font-weight: 600; font-size: 18px; letter-spacing: -0.01em; }
  .state { display: flex; align-items: center; gap: 6px; font-size: 12px; color: var(--muted); }
  .dot { width: 8px; height: 8px; border-radius: 4px; flex: none; }
  .page-title { display: none; font-size: 22px; font-weight: 600; }
  .chip { min-height: 32px; padding: 0 12px; border-radius: 99px; background: var(--amber); color: #101518; font-weight: 600; font-size: 13px; }
  .drop { position: absolute; top: 58px; right: 12px; left: 12px; z-index: 5; background: var(--card); border: 1px solid var(--edge); border-radius: 16px; padding: 14px; display: flex; flex-direction: column; gap: 8px; box-shadow: 0 12px 32px #0008; }
  .scroll { flex: 1; overflow-y: auto; padding: 6px 16px 24px; display: flex; flex-direction: column; gap: 12px; }
  /* Screens stack their parts here. A part keeps its own height: without this, a card (overflow: hidden) is squeezed when the page is taller than the window. */
  .scroll > :global(*) { flex-shrink: 0; }

  .tabs { height: calc(64px + env(safe-area-inset-bottom)); padding-bottom: env(safe-area-inset-bottom); background: var(--deep); border-top: 1px solid var(--line); display: grid; grid-template-columns: repeat(5, minmax(0, 1fr)); flex: none; }
  .tabs a { display: flex; align-items: center; justify-content: center; font-size: 13px; color: var(--muted); text-decoration: none; box-shadow: inset 0 2px 0 transparent; }
  .tabs a.on { color: var(--amber); font-weight: 600; box-shadow: inset 0 2px 0 var(--amber); }
  .item { position: relative; display: inline-flex; align-items: center; gap: 8px; }
  .tabs .mark { position: absolute; top: -16px; right: -9px; display: flex; }
  @media (max-width: 359px) { .tabs a { font-size: 12px; } }
  .mark { display: flex; }

  .veil { position: absolute; inset: 0; background: #080b0dcc; display: flex; align-items: flex-end; justify-content: center; padding: 16px; z-index: 30; }
  .dialog { width: 100%; max-width: 420px; background: var(--card); border-radius: 20px; padding: 20px; display: flex; flex-direction: column; gap: 10px; }

  @media (min-width: 860px) {
    .shell { flex-direction: row; }
    .side { display: flex; flex-direction: column; gap: 6px; width: 232px; flex: none; background: var(--deep); border-right: 1px solid var(--line); padding: 24px 16px; }
    .side .brand { padding: 0 10px; font-size: 20px; }
    .side .state { padding: 0 10px 18px; font-size: 13px; }
    .side .status-text { white-space: normal; overflow-wrap: anywhere; }
    .side nav { display: flex; flex-direction: column; gap: 4px; }
    .side nav a { min-height: 44px; border-radius: 10px; display: flex; align-items: center; padding: 0 12px; color: var(--soft); text-decoration: none; }
    .side nav a.on { background: var(--amber-bg); color: var(--amber); font-weight: 600; }
    .tabs, .phone-brand { display: none; }
    .page-title { display: block; }
    .top { padding: 22px 32px 14px; border-bottom: 1px solid var(--line); }
    .scroll { padding: 24px 32px 48px; gap: 16px; }
    .drop { left: auto; width: 360px; top: 70px; right: 32px; }
    .veil { align-items: center; }
  }
</style>
