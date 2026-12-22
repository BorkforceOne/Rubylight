<script lang="ts">
  /**
   * The pairing flow's frame: three steps on one line and one sentence that says what to do now,
   * around the panel that does the pairing. The current step follows the host (a waiting PIN
   * request, a device that just paired), so the rail never runs ahead of what happened.
   */
  import type { Snippet } from 'svelte';
  import Icon from '../Icon.svelte';
  import { pairingLead, pairingStage, pairingSteps, type PairingFacts } from './pairing-steps';

  let { facts, children, showLead = true }: { facts: PairingFacts; children: Snippet; showLead?: boolean } = $props();

  const stage = $derived(pairingStage(facts));
  const steps = $derived(pairingSteps(stage, facts.off));
  const lead = $derived(pairingLead(facts));
</script>

<div class="cinema {stage}">
  {#if !facts.off || stage === 'ready'}
    <ol class="rail" aria-label="Pairing steps">
      {#each steps as step (step.id)}
        <li class={step.state} aria-current={step.state === 'now' ? 'step' : undefined}>
          <span class="line" aria-hidden="true"></span>
          <span class="title">{#if step.state === 'done'}<Icon name="check" size={14} />{/if}{step.title}{#if step.state === 'done'}<span class="visually-hidden">: done</span>{/if}</span>
        </li>
      {/each}
    </ol>
  {/if}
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
  .rail {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-2);
    max-width: 480px;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: grid;
    align-content: start;
    gap: var(--space-1-5);
    min-width: 0;
    color: var(--muted);
    font-size: var(--text-xs);
    font-weight: var(--weight-medium);
  }
  .line {
    height: 4px;
    border-radius: var(--radius-pill);
    background: var(--control);
    transition: background-color var(--duration-base) var(--ease-standard);
  }
  .now {
    color: var(--ink);
    font-weight: var(--weight-semibold);
  }
  .now .line { background: var(--ink); }
  .done { color: var(--ink-2); }
  .title { display: inline-flex; align-items: flex-start; gap: var(--space-1); }
  .title :global(svg) { flex: none; height: 1lh; color: var(--ok); }
  .done .line { background: var(--ok); }
  /* A phone: each as wide as its words need, so none of them breaks. */
  @container (max-width: 420px) {
    .rail { grid-template-columns: repeat(3, auto); }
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
