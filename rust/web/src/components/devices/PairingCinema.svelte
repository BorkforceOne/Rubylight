<script lang="ts">
  import type { Snippet } from 'svelte';
  import { pairingLead, pairingStage, type PairingFacts } from './pairing-steps';

  let { facts, children, showLead = true }: { facts: PairingFacts; children: Snippet; showLead?: boolean } = $props();

  const stage = $derived(pairingStage(facts));
  const lead = $derived(pairingLead(facts));
</script>

<div class="cinema {stage}">
  {#if showLead}
    <!-- Once paired, the device's own card says it; the sentence stays for screen readers. -->
    <p class="lead" class:visually-hidden={stage === 'ready'} role="status">{#key stage}<span>{lead}</span>{/key}</p>
  {/if}
  {@render children()}
</div>

<style>
  .cinema {
    display: grid;
    gap: var(--space-4);
    min-width: 0;
  }
  .lead span { animation: console-fade var(--duration-base) var(--ease-enter); }
  .lead {
    max-width: 60ch;
    text-wrap: pretty;
    overflow-wrap: anywhere;
    color: var(--ink-2);
    font-size: var(--text-md);
  }
</style>
