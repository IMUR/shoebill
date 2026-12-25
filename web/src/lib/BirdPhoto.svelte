<!--
  A bird's picture. A photograph from Wikimedia Commons is used when the
  device has one for this bird (docs/UI-PLAN.md, task 9); otherwise a
  silhouette, tinted differently for each bird. `grey` is for a bird that has
  been heard but not seen. `fill` lets a picture take its container's whole
  shape (the bird card's hero) instead of a fixed round badge.
-->
<script lang="ts">
  import { photos } from './photos.svelte';
  import { birdTint } from './tint';

  let { sci, size = 40, grey = false, square = false, bare = false, fill = false }: { sci: string; size?: number; grey?: boolean; square?: boolean; bare?: boolean; fill?: boolean } = $props();
  let tint = $derived(birdTint(sci));
  // In a filling frame (the bird card's hero) the silhouette keeps the size that frame used.
  let iconSize = $derived((fill ? 120 : bare ? size : size * 0.64));

  // The load is a side effect, so it lives in $effect; the picture itself is a
  // pure read, which re-runs when the store's answer for this bird changes.
  let url = $derived(photos.get(sci) ?? '');
  $effect(() => {
    if (photos.get(sci) === undefined) photos.load(sci);
  });
</script>

<span
  class="photo"
  class:grey
  class:picture={url !== ''}
  style:width={fill ? '100%' : size + 'px'}
  style:height={fill ? '100%' : size + 'px'}
  style:border-radius={fill ? '0' : square ? '14px' : '50%'}
  style:background={bare || fill ? 'transparent' : grey ? 'var(--deep)' : tint + '33'}
  style:border-width={bare || fill ? '0' : '1px'}
  style:border-color={grey ? 'var(--edge)' : 'transparent'}
>
  {#if url !== ''}
    <img src={url} alt="" loading="lazy" />
  {:else}
    <svg width={iconSize} height={iconSize} viewBox="0 0 64 64" fill={grey ? 'var(--edge)' : tint} aria-hidden="true">
      <ellipse cx="29" cy="38" rx="17" ry="11.5" transform="rotate(-18 29 38)" /><circle cx="43" cy="24" r="9" />
      <path d="M50 20l10 4-9 4z" /><path d="M17 40L4 53l7 3 12-10z" /><path d="M27 48v9h2.5v-9zM34 47v10h2.5V47z" />
    </svg>
  {/if}
</span>

<style>
  .photo { flex: none; display: inline-flex; align-items: center; justify-content: center; border: 1px solid transparent; overflow: hidden; }
  .grey { border-style: dashed; }
  img { width: 100%; height: 100%; object-fit: cover; display: block; }
  .picture { background: #141b20; }
  .grey img { filter: grayscale(1); }
</style>
