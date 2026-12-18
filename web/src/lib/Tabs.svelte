<!--
  The row of tabs inside a page (Activity / Live / Ignored, Day / Week / Month).
  A tab may carry a small count.
-->
<script lang="ts">
  export interface Tab {
    id: string;
    label: string;
    count?: number | null;
  }

  let { tabs, value, onchange, label }: { tabs: Tab[]; value: string; onchange: (id: string) => void; label: string } = $props();
</script>

<div class="tabs" role="tablist" aria-label={label} style:grid-template-columns={`repeat(${tabs.length}, minmax(0, 1fr))`}>
  {#each tabs as t (t.id)}
    <button role="tab" aria-selected={value === t.id} class:on={value === t.id} onclick={() => onchange(t.id)}>
      <span>{t.label}</span>
      {#if t.count != null}<span class="mono n">{t.count}</span>{/if}
    </button>
  {/each}
</div>

<style>
  .tabs { display: grid; gap: 6px; }
  button { min-height: 44px; border-radius: 12px; border: 1px solid var(--edge); display: flex; align-items: center; justify-content: center; gap: 6px; padding: 0 6px; font-size: 14px; white-space: nowrap; }
  button.on { border-color: var(--amber); background: var(--amber-bg); color: var(--amber); }
  .n { font-size: 12px; opacity: 0.8; }
</style>
