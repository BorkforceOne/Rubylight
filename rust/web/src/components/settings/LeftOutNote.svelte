<script lang="ts">
  import type { Check } from '../../lib/host-readiness';
  import { refreshMetadata } from '../../lib/session.svelte';
  import ReviewFix from '../overview/ReviewFix.svelte';

  let { check }: { check: Check } = $props();
</script>

<!-- Under the setting whose codec or feature is left out since the graphics driver crashed. -->
<div class="left-out" data-left-out>
  <p>{check.text}</p>
  <ReviewFix {check} onrecheck={() => void refreshMetadata().catch(() => {})} />
</div>

<style>
  .left-out {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2) var(--space-4);
    padding: 0 var(--inset) var(--space-4);
  }
  p {
    flex: 1 1 30ch;
    margin: 0;
    color: var(--warn);
    font-size: var(--text-sm);
  }
</style>
