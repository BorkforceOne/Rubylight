<script module lang="ts">
  /** Failures can arrive above the visible part of a scrolled panel. Keep keyboard focus in place. */
  export function revealFailure(element: HTMLElement) {
    element.scrollIntoView({ block: 'nearest' });
  }
</script>

<script lang="ts">
  /**
   * The frame every panel of the browser desktop shares: a sheet at the side of a wide window, from
   * the bottom on a phone, with one heading, a way out and a body that scrolls. It is opaque, since
   * a blur over the picture costs frames.
   *
   * The panel takes the keyboard when it opens, so Escape closes it, and hands it back to the
   * control that opened it.
   */
  import type { Snippet } from 'svelte';
  import WorkButton from './WorkButton.svelte';

  let {
    title,
    closeLabel,
    lead,
    foot,
    onclose,
    children,
  }: {
    title: string;
    /** What the way out is called: "Close files". */
    closeLabel: string;
    /** One muted line under the heading, for a fact that is nowhere else. */
    lead?: string;
    /** Buttons that stay in sight while the body scrolls. */
    foot?: Snippet;
    onclose: () => void;
    children: Snippet;
  } = $props();

  const id = $props.id();
  let panel = $state<HTMLElement>();

  $effect(() => {
    const element = panel;
    if (!element) return;
    const opener = document.activeElement;
    element.focus({ preventScroll: true });
    return () => {
      const held = document.activeElement;
      const ours = !held || held === document.body || element.contains(held);
      if (ours && opener instanceof HTMLElement && opener.isConnected) opener.focus({ preventScroll: true });
    };
  });

  function keydown(event: KeyboardEvent) {
    if (event.key !== 'Escape' || event.defaultPrevented) return;
    event.preventDefault();
    event.stopPropagation();
    onclose();
  }
</script>

<!-- svelte-ignore a11y_no_noninteractive_element_interactions (Escape closes it from anywhere inside) -->
<aside class="panel" bind:this={panel} tabindex="-1" aria-labelledby="{id}-title" onkeydown={keydown}>
  <header>
    <div class="words">
      <h2 id="{id}-title">{title}</h2>
      {#if lead}<p>{lead}</p>{/if}
    </div>
    <WorkButton variant="ghost" icon="x" label={closeLabel} onclick={onclose} />
  </header>
  <div class="content">{@render children()}</div>
  {#if foot}<footer>{@render foot()}</footer>{/if}
</aside>

<style>
  .panel {
    display: flex;
    flex-direction: column;
    width: 100%;
    max-height: 100%;
    min-height: 0;
    border-radius: var(--radius-lg);
    background: var(--panel-raised);
    color: var(--ink);
    box-shadow: var(--edge), var(--shadow-pop);
    font-size: var(--text-sm);
    animation: enter var(--duration-base) var(--ease-enter);
  }
  .panel:focus {
    outline: none;
  }
  header {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: var(--space-3);
    padding: var(--space-4) var(--space-3) var(--space-3) var(--inset);
  }
  .words {
    display: grid;
    gap: var(--space-1);
    min-width: 0;
    /* The heading sits on the middle of the button beside it. */
    padding-block: calc((var(--control-height) - var(--text-lg) * var(--leading-tight)) / 2);
  }
  .words p {
    color: var(--muted);
    line-height: var(--leading-snug);
  }
  .content {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-5);
    align-content: start;
    min-height: 0;
    padding: 0 var(--inset) var(--inset);
    overflow-y: auto;
    overscroll-behavior: contain;
  }
  footer {
    display: flex;
    flex-wrap: wrap;
    justify-content: flex-end;
    gap: var(--space-2);
    padding: var(--space-3) var(--inset) var(--space-4);
    border-top: 1px solid var(--line);
  }
  /* What the panels are made of: a titled part, its list of rows, a row's name and its muted facts. */
  .content :global(.notice:has(> .failure-text)) {
    flex-wrap: wrap;
  }
  .content :global(section) {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-3);
  }
  .content :global(h3) {
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    letter-spacing: normal;
    line-height: var(--leading-snug);
  }
  .content :global(.rows) {
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .content :global(.rows > li) {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-3);
    min-height: calc(var(--control-height) + var(--space-3));
    padding-block: var(--space-1-5);
  }
  .content :global(.rows > li + li) {
    border-top: 1px solid var(--line);
  }
  .content :global(.what) {
    display: grid;
    flex: 1 1 0;
    gap: 2px;
    min-width: min(9rem, 100%);
  }
  .content :global(.name) {
    font-weight: var(--weight-semibold);
    line-height: var(--leading-snug);
    overflow-wrap: anywhere;
  }
  .content :global(.fact) {
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: var(--leading-snug);
  }
  .content :global(.quiet) {
    color: var(--ink-2);
    line-height: var(--leading-snug);
    text-wrap: pretty;
  }
  .content :global(.buttons) {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }
  /* On a raised sheet the tint alone is faint, so a notice has its edge. */
  .content :global(.notice) {
    margin: 0;
    border: 1px solid var(--line);
  }
  .content :global(.notice.warn) {
    border-color: var(--warn-line);
  }
  .content :global(.notice.danger) {
    border-color: var(--danger-line);
  }
  @keyframes enter {
    from {
      opacity: 0;
      transform: translateX(var(--space-4));
    }
  }
  @media (max-width: 700px) {
    .panel {
      border-end-start-radius: 0;
      border-end-end-radius: 0;
      padding-bottom: env(safe-area-inset-bottom);
      animation-name: rise;
    }
    @keyframes rise {
      from {
        opacity: 0;
        transform: translateY(var(--space-5));
      }
    }
  }
  @media (forced-colors: active) {
    .panel {
      border: 1px solid CanvasText;
    }
  }
</style>
