<script lang="ts">
  export type IconName =
    | 'star' | 'plus' | 'down' | 'right' | 'left' | 'wave' | 'play' | 'pause' | 'trash' | 'speaker'
    | 'locate' | 'pin' | 'ban' | 'check' | 'close' | 'alert' | 'eye';

  let { name, size = 18, filled = false, color = 'currentColor' }: { name: IconName; size?: number; filled?: boolean; color?: string } = $props();

  const paths: Partial<Record<IconName, string>> = {
    star: 'M12 3l2.7 5.6 6.1.9-4.4 4.3 1 6.1L12 17l-5.4 2.9 1-6.1L3.2 9.5l6.1-.9z',
    plus: 'M12 5v14M5 12h14',
    down: 'M6 9l6 6 6-6',
    right: 'M9 6l6 6-6 6',
    left: 'M15 6l-6 6 6 6',
    wave: 'M3 12h2l2-6 3 12 3-9 2 5 2-2h4',
    play: 'M8 5l11 7-11 7z',
    pause: 'M8 5v14M16 5v14',
    trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13',
    speaker: 'M4 9v6h4l5 4V5L8 9zM16 9a4 4 0 0 1 0 6M18.5 6.5a8 8 0 0 1 0 11',
    locate: 'M12 2v4M12 18v4M2 12h4M18 12h4',
    check: 'M5 12.5l4.5 4.5L19 7.5',
    close: 'M6 6l12 12M18 6L6 18',
    alert: 'M12 7v6M12 16.5v.5',
  };
</script>

<svg width={size} height={size} viewBox="0 0 24 24" fill={filled ? color : 'none'} stroke={color} stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">
  {#if name === 'pin'}
    <path d="M12 21s-6-5.2-6-10a6 6 0 1 1 12 0c0 4.8-6 10-6 10z" /><circle cx="12" cy="11" r="2" />
  {:else if name === 'ban'}
    <circle cx="12" cy="12" r="8" /><path d="M6.5 6.5l11 11" />
  {:else if name === 'locate'}
    <circle cx="12" cy="12" r="5" /><path d={paths.locate} />
  {:else if name === 'eye'}
    <path d="M2.5 12S6 5.5 12 5.5 21.5 12 21.5 12 18 18.5 12 18.5 2.5 12 2.5 12z" /><circle cx="12" cy="12" r="2.8" />
  {:else}
    <path d={paths[name]} />
  {/if}
</svg>
