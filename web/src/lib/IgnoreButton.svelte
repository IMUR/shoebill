<!--
  Ignore this bird: it is no longer saved or shown, until you un-ignore it on
  the Ignored tab. Applies at once, with Undo. `onignored` runs after it
  worked, e.g. to leave the bird's page.
-->
<script lang="ts">
  import Icon from './Icon.svelte';
  import { ignore } from './state.svelte';

  let { sci, com, labelled = false, onignored }: { sci: string; com: string; labelled?: boolean; onignored?: () => void } = $props();

  async function tap(e: MouseEvent) {
    e.stopPropagation();
    if (await ignore({ sci, com })) onignored?.();
  }
</script>

<button class={labelled ? 'btn' : 'icon-btn'} aria-label={labelled ? undefined : `Ignore ${com}`} onclick={tap}>
  <Icon name="ban" size={labelled ? 18 : 22} />
  {#if labelled}Ignore{/if}
</button>
