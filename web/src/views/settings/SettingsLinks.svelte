<!--
  The entries at the top of Settings that open their own pages.
  FOUNDATION VERSION: task 4 in docs/UI-PLAN.md folds this into the Settings screen.
-->
<script lang="ts">
  import Icon from '../../lib/Icon.svelte';
  import { href } from '../../lib/router.svelte';
  import { app } from '../../lib/state.svelte';
</script>

{#if app.alert}
  <section class="problem" role="alert">
    <div class="title">The device is not listening</div>
    <div class="small">{app.status?.problem || 'No sound is arriving from the microphone'}. Nothing is being heard or saved.</div>
  </section>
{/if}

<section class="card">
  <a class="entry" href={href('settings', 'local-birds')}>
    <span class="grow"><span class="name">Local birds</span><span class="small muted">View the list or add a bird</span></span>
    <Icon name="right" color="var(--muted)" />
  </a>
  <a class="entry" href={href('settings', 'device')}>
    <span class="grow"><span class="name">Device</span><span class="small muted">What it has been doing, memory and storage</span></span>
    <Icon name="right" color="var(--muted)" />
  </a>
</section>

<style>
  .entry { display: flex; align-items: center; gap: 12px; min-height: 60px; padding: 8px 16px; color: var(--text); text-decoration: none; border-top: 1px solid var(--line); }
  .entry:first-child { border-top: none; }
  .entry:hover { background: var(--line); }
  .name { display: block; font-weight: 600; }
  .grow span { display: block; }
  .problem { border: 1px solid var(--red); background: #2a1a18; border-radius: 18px; padding: 16px; display: flex; flex-direction: column; gap: 4px; }
  .problem .title { color: #f08a80; }
</style>
