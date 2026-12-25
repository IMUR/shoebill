<!-- The one message that appears after you change something, with Undo when it can be undone. -->
<script lang="ts">
  import { app, runUndo } from './state.svelte';
</script>

{#if app.toast}
  <div class="toast" role="status">
    <span>{app.toast.text}</span>
    {#if app.toast.undo}<button onclick={runUndo}>Undo</button>{/if}
  </div>
{/if}

<style>
  .toast { position: absolute; left: 50%; bottom: calc(84px + env(safe-area-inset-bottom)); transform: translateX(-50%); background: var(--teal); color: #0b1a1a; font-weight: 500; padding: 0 6px 0 16px; min-height: 44px; border-radius: 99px; font-size: 14px; display: flex; align-items: center; gap: 4px; width: max-content; max-width: calc(100% - 24px); z-index: 20; }
  span { padding: 0 10px 0 0; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  button { font-weight: 700; text-decoration: underline; min-height: 44px; padding: 0 12px; color: #0b1a1a; }
  @media (min-width: 860px) {
    .toast { bottom: 32px; }
  }
</style>
