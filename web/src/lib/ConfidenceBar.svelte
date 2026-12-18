<!-- How sure the bird model was: a bar and a percentage. `value` is 0 to 1. -->
<script lang="ts">
  import { pct } from './api';

  let { value, tone = 'amber' }: { value: number; tone?: 'amber' | 'muted' } = $props();
</script>

<span class="conf">
  <span class="bar"><span style:width={pct(value)} style:background={tone === 'muted' ? 'var(--muted)' : 'var(--amber)'}></span></span>
  <span class="mono n">{pct(value)}</span>
</span>

<style>
  .conf { display: flex; align-items: center; gap: 10px; flex: 1; min-width: 0; }
  .bar { flex: 1; }
  .n { font-size: 13px; width: 38px; text-align: right; flex: none; }
</style>
