<!--
  The small mark on a menu item: a count in amber, or a `!` in red.
  `label` says what it means, for people who cannot see it.
-->
<script lang="ts">
  let { value, tone = 'amber', label }: { value: string | number; tone?: 'amber' | 'red'; label: string } = $props();
</script>

<span class="badge mono" class:red={tone === 'red'} role="img" aria-label={label}>{value}</span>

<style>
  .badge { min-width: 18px; height: 18px; padding: 0 5px; border-radius: 9px; background: var(--amber); color: #101518; font-size: 11px; font-weight: 600; line-height: 1; display: inline-flex; align-items: center; justify-content: center; }
  .red { background: var(--red); }
</style>
