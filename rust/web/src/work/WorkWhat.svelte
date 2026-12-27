<script lang="ts">
  /**
   * What the picture shows: which display, and which of its apps or the whole desktop. The host has
   * the last word, so each menu goes back to what it confirmed until it confirms the new choice.
   */
  import type { WorkDisplayTarget, WorkPresentationTarget } from '../lib/webrtc/work';

  let {
    displays = [],
    activeDisplayId = null,
    presentations = [],
    activePresentationId = null,
    switchingPresentation = false,
    wide = false,
    onswitchdisplay,
    onswitchpresentation,
  }: {
    displays?: WorkDisplayTarget[];
    activeDisplayId?: string | null;
    presentations?: WorkPresentationTarget[];
    activePresentationId?: string | null;
    switchingPresentation?: boolean;
    /** Filled menus across the whole width, not quiet ones in the bar. */
    wide?: boolean;
    onswitchdisplay: (displayId: string) => void;
    onswitchpresentation: (presentationId: string) => void;
  } = $props();

  type Change = Event & { currentTarget: HTMLSelectElement };
  const display = $derived(activeDisplayId ?? displays[0]?.id ?? '');
  const presentation = $derived(activePresentationId ?? presentations[0]?.id ?? '');

  function pickDisplay(event: Change) {
    const select = event.currentTarget;
    onswitchdisplay(select.value);
    select.value = display;
  }
  function pickPresentation(event: Change) {
    const select = event.currentTarget;
    onswitchpresentation(select.value);
    select.value = presentation;
  }
</script>

{#if displays.length > 1}
  <select class="select" class:wide aria-label="Which display" value={display} onchange={pickDisplay}>
    {#each displays as d (d.id)}<option value={d.id}>{d.label} ({d.width} × {d.height})</option>{/each}
  </select>
{/if}
{#if presentations.length > 0}
  <select class="select" class:wide aria-label="What to show" disabled={switchingPresentation} value={presentation} onchange={pickPresentation}>
    {#each presentations as p (p.id)}<option value={p.id}>{p.label}</option>{/each}
  </select>
{/if}

<style>
  .select {
    font-size: var(--text-sm);
  }
  .select:not(.wide) {
    width: auto;
    max-width: 13rem;
    field-sizing: content;
    background-color: transparent;
  }
  .select:not(.wide):hover:not(:disabled) {
    background-color: var(--control);
  }
</style>
