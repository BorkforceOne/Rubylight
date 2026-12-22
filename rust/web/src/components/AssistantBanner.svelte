<script lang="ts">
  // On every page: an AI assistant waits for the owner, to be let in or for a suggested setting.
  import { ASSISTANT_PAGE } from '../lib/assistant';
  import Banner from './Banner.svelte';
  import Button from './Button.svelte';
</script>

<Banner tone="accent" title="An AI assistant is waiting for you" live>
  It asks for access to stream measurements, or suggests a setting. Nothing happens until you decide.
  {#snippet actions()}
    <Button size="sm" variant="primary" href={ASSISTANT_PAGE}>Review</Button>
  {/snippet}
</Banner>
