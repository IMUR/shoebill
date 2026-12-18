<!--
  The star. Give it the bird and what the list it came from said (`starred`);
  it follows later changes by itself and applies a tap at once, with Undo.
  `labelled` shows the word beside the star, for cards and pages.
-->
<script lang="ts">
  import Icon from './Icon.svelte';
  import { choice, setStarred } from './state.svelte';

  let { sci, com, starred = false, labelled = false }: { sci: string; com: string; starred?: boolean; labelled?: boolean } = $props();

  let on = $derived(choice(sci, { starred }).starred);
</script>

<button
  class={labelled ? 'btn' : 'icon-btn'}
  aria-pressed={on}
  aria-label={labelled ? undefined : on ? `Remove ${com} from favorites` : `Add ${com} to favorites`}
  onclick={(e) => { e.stopPropagation(); setStarred({ sci, com }, !on); }}
>
  <Icon name="star" size={labelled ? 18 : 22} filled={on} color={on || labelled ? 'var(--amber)' : 'currentColor'} />
  {#if labelled}{on ? 'Favorited' : 'Favorite'}{/if}
</button>
