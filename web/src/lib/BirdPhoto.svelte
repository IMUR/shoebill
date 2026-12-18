<!--
  A bird's picture in a round frame. Until photos are built (task 9 in
  docs/UI-PLAN.md) it is a silhouette, tinted differently for each bird.
  `grey` is for a bird that has been heard but not seen.
-->
<script lang="ts">
  let { sci, size = 40, grey = false, square = false }: { sci: string; size?: number; grey?: boolean; square?: boolean } = $props();

  const TINTS = ['#e8665a', '#e07ab0', '#8fb0c4', '#c09a64', '#e3cf52', '#cdbda6', '#8d9bb0', '#c9936f', '#e6b93f', '#a78be0', '#6cc3bf', '#ee9140'];

  let tint = $derived.by(() => {
    let h = 0;
    for (let i = 0; i < sci.length; i++) h = (h * 31 + sci.charCodeAt(i)) >>> 0;
    return TINTS[h % TINTS.length];
  });
</script>

<span
  class="photo"
  class:grey
  style:width={size + 'px'}
  style:height={size + 'px'}
  style:border-radius={square ? '14px' : '50%'}
  style:background={grey ? 'var(--deep)' : tint + '33'}
  style:border-color={grey ? 'var(--edge)' : 'transparent'}
>
  <svg width={size * 0.64} height={size * 0.64} viewBox="0 0 64 64" fill={grey ? 'var(--edge)' : tint} aria-hidden="true">
    <ellipse cx="29" cy="38" rx="17" ry="11.5" transform="rotate(-18 29 38)" /><circle cx="43" cy="24" r="9" />
    <path d="M50 20l10 4-9 4z" /><path d="M17 40L4 53l7 3 12-10z" /><path d="M27 48v9h2.5v-9zM34 47v10h2.5V47z" />
  </svg>
</span>

<style>
  .photo { flex: none; display: inline-flex; align-items: center; justify-content: center; border: 1px solid transparent; }
  .grey { border-style: dashed; }
</style>
