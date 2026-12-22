<script lang="ts">
  import type { Snippet } from 'svelte';
  import Disclosure from './Disclosure.svelte';

  let {
    title,
    description,
    meta,
    facts,
    actions,
    flush = false,
    collapsible = false,
    open = $bindable(false),
    level = 2,
    id,
    children,
  }: {
    title?: string;
    description?: string;
    /** Quiet text after a collapsible panel's title. */
    meta?: string;
    /** Pills after a collapsible panel's title, in place of `meta`. */
    facts?: Snippet;
    actions?: Snippet;
    /** Content reaches the panel's edges (tables, lists). */
    flush?: boolean;
    /** A folding card: the console's one disclosure, its title the same heading as an open panel's. */
    collapsible?: boolean;
    open?: boolean;
    /** Heading level of the title: 3 inside a titled page section. It looks the same. */
    level?: 2 | 3;
    /** An id for links into the page, on the panel itself. */
    id?: string;
    children: Snippet;
  } = $props();
</script>

{#if collapsible}
  <Disclosure title={title ?? ''} {description} {meta} {facts} bind:open {level} {flush} {id}>{@render children()}</Disclosure>
{:else}
  <section class="panel" {id}>
    {#if title || actions}
      <header>
        <div>
          {#if title}<svelte:element this={level === 3 ? 'h3' : 'h2'} class="title">{title}</svelte:element>{/if}
          {#if description}<p class="muted">{description}</p>{/if}
        </div>
        {#if actions}<div class="actions">{@render actions()}</div>{/if}
      </header>
    {/if}
    <div class="surface" class:body={!flush}>
      {@render children()}
    </div>
  </section>
{/if}

<style>
  /* The title sits on the page and only the content on a surface, so a page reads as
     headings and content instead of a stack of framed boxes. */
  .panel {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-3);
    min-width: 0;
    scroll-margin-top: var(--sticky-offset, var(--space-4));
  }
  header {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-3) var(--space-4);
  }
  header > div {
    min-width: 0;
  }
  /* A state or one quiet button stays on the title's line; the words beside it wrap instead. */
  header:has(> .actions > :global(:is(.pill, .button.ghost):only-child)) {
    flex-wrap: nowrap;
  }
  header > .actions:has(> :global(.button.ghost:only-child)) {
    flex: none;
  }
  header:has(> .actions > :global(.pill:only-child)) {
    align-items: flex-start;
  }
  .title {
    font-size: var(--text-lg);
    letter-spacing: var(--tracking-tight);
  }
  h3.title {
    font-size: var(--text-md);
  }
  header p {
    max-width: 70ch;
    font-size: var(--text-sm);
    margin-top: var(--space-1);
  }
  .actions {
    display: flex;
    gap: var(--space-2);
    flex-wrap: wrap;
    justify-content: flex-end;
  }
  /* A quiet button has no edge to see, so its words end where the surface below does. */
  .actions:has(> :global(.button.ghost:last-child)) {
    margin-inline-end: calc(-1 * (var(--space-3) + 3px));
  }
  .surface {
    min-width: 0;
    border-radius: var(--radius-lg);
    background: var(--panel);
    box-shadow: var(--edge), var(--shadow);
  }
  .body {
    padding: var(--inset);
  }
  /* A titled part inside another surface is only a heading and its content. */
  :global(.surface) .surface,
  :global(.disclosure.card) .surface {
    border-radius: 0;
    background: none;
    box-shadow: none;
  }
  :global(.surface) .body,
  :global(.disclosure.card) .body {
    padding: 0;
  }
</style>
