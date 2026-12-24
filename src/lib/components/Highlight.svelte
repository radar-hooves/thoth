<script lang="ts">
  import { highlightParts } from '../utils/history';

  let { text, query = '' }: { text: string; query?: string } = $props();
</script>

{#each highlightParts(text, query) as part, i (i)}{#if part.match}<mark
      class="bg-primary/30 text-foreground rounded-sm font-semibold">{part.text}</mark
    >{:else}{part.text}{/if}{/each}
