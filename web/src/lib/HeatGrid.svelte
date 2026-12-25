<!--
  Birds down the side, the 24 hours of the day across, each cell shaded by how
  often the bird was heard in that hour. Used by Timeline (one day), Stats
  (a period) and the bird card (one row).

  - `max`: the count that gets the strongest shade (the response's `max_cell`).
  - `onpick`: makes the cells tappable; called with the row and the hour.
  - `picked`: the cell to outline.
  - `labels: false` leaves out the bird names (for a single row on a card).
-->
<script lang="ts">
  import { hourLabel } from './api';
  import type { HourRow } from './api/HourRow';
  import { href } from './router.svelte';

  let {
    rows,
    max,
    onpick,
    picked = null,
    labels = true,
    labelWidth = 120,
  }: {
    rows: HourRow[];
    max: number;
    onpick?: (row: HourRow, hour: number) => void;
    picked?: { sci: string; hour: number } | null;
    labels?: boolean;
    labelWidth?: number;
  } = $props();

  const shade = (n: number) => (n ? `rgba(240, 180, 76, ${(0.22 + 0.78 * Math.min(1, n / Math.max(1, max))).toFixed(2)})` : 'var(--line)');
  const said = (row: HourRow, hour: number) => `${row.com}, ${hourLabel(hour)}, heard ${row.hours[hour]} ${row.hours[hour] === 1 ? 'time' : 'times'}`;
</script>

<div class="grid" class:single={!labels} style:--label={labelWidth + 'px'}>
  <div class="line axis mono" aria-hidden="true">
    {#if labels}<span class="name"></span>{/if}
    <div class="ticks"><span>{hourLabel(0)}</span><span>{hourLabel(6)}</span><span>{hourLabel(12)}</span><span>{hourLabel(18)}</span></div>
  </div>
  {#each rows as row (row.sci)}
    <div class="line">
      {#if labels}<a class="name" href={href('bird', row.sci)}>{row.com}</a>{/if}
      <div class="cells">
        {#each row.hours as n, hour (hour)}
          {#if onpick}
            <button
              class="cell tap"
              class:picked={picked?.sci === row.sci && picked.hour === hour}
              style:background={shade(n)}
              aria-label={said(row, hour)}
              disabled={!n}
              onclick={() => onpick(row, hour)}
            ></button>
          {:else}
            <span class="cell" style:background={shade(n)} title={n ? said(row, hour) : undefined}></span>
          {/if}
        {/each}
      </div>
    </div>
  {/each}
</div>

<style>
  .grid { display: flex; flex-direction: column; gap: 6px; min-width: 0; }
  .single .axis { order: 1; }
  .line { display: flex; align-items: center; gap: 8px; }
  .name { width: var(--heat-label, var(--label)); flex: none; font-size: 13px; color: var(--soft); text-decoration: none; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
  a.name:hover { color: var(--amber); }
  .ticks { flex: 1; display: grid; grid-template-columns: repeat(4, minmax(0, 1fr)); font-size: 11px; color: var(--muted); }
  .cells { flex: 1; min-width: 0; display: grid; grid-template-columns: repeat(24, minmax(0, 1fr)); gap: 1px; }
  .cell { height: 28px; border-radius: 3px; display: block; }
  .single .cell { height: 22px; }
  .tap:disabled { cursor: default; }
  .picked { box-shadow: inset 0 0 0 2px var(--teal); }
</style>
