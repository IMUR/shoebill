<!--
  A dropdown that picks one of a few options: "Sort  Recent ▾".
  Closes when you pick, press Escape, or click anywhere else.
-->
<script lang="ts">
  import Icon from './Icon.svelte';

  export interface Option {
    id: string;
    label: string;
  }

  let { label, options, value, onchange }: { label: string; options: Option[]; value: string; onchange: (id: string) => void } = $props();

  let open = $state(false);
  let root: HTMLDivElement;
  let current = $derived(options.find((o) => o.id === value)?.label ?? '');

  function pick(id: string) {
    open = false;
    if (id !== value) onchange(id);
  }
  function outside(e: PointerEvent) {
    if (open && !root.contains(e.target as Node)) open = false;
  }
  function keys(e: KeyboardEvent) {
    if (e.key === 'Escape' && open) {
      open = false;
      e.stopPropagation();
    }
  }
</script>

<svelte:document onpointerdown={outside} />

<div class="menu" bind:this={root} onkeydown={keys} role="presentation">
  <button class="btn trigger" aria-haspopup="listbox" aria-expanded={open} onclick={() => (open = !open)}>
    <span class="muted">{label}</span>{current}<Icon name="down" size={16} color="var(--muted)" />
  </button>
  {#if open}
    <div class="list" role="listbox" aria-label={label}>
      {#each options as o (o.id)}
        <button role="option" aria-selected={o.id === value} class:on={o.id === value} onclick={() => pick(o.id)}>
          <span class="grow">{o.label}</span>
          {#if o.id === value}<Icon name="check" size={16} />{/if}
        </button>
      {/each}
    </div>
  {/if}
</div>

<style>
  .menu { position: relative; }
  .trigger { min-height: 40px; padding: 0 10px 0 12px; gap: 6px; font-size: 14px; }
  .list { position: absolute; top: 44px; left: 0; z-index: 15; min-width: 170px; background: var(--card); border: 1px solid var(--edge); border-radius: 12px; padding: 4px; box-shadow: 0 8px 24px #0006; }
  .list button { width: 100%; min-height: 44px; padding: 0 12px; border-radius: 8px; display: flex; align-items: center; gap: 8px; text-align: left; }
  .list button:hover { background: var(--line); }
  .list button.on { color: var(--amber); font-weight: 600; }
</style>
