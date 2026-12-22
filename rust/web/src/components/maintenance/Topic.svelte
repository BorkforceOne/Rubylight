<script lang="ts">
  /**
   * One thing to check or put right, as a line of a surface: its name and state, a sentence, the
   * buttons beside it, and underneath only what there is more to say.
   */
  import type { Snippet } from 'svelte';
  import StatusPill, { type Status } from '../StatusPill.svelte';

  let {
    id,
    title,
    level = 3,
    state,
    text,
    live = false,
    actions,
    children,
  }: {
    /** An id for links into the page, on the line itself. */
    id?: string;
    title: string;
    level?: 2 | 3;
    state?: { status: Status; label: string } | null;
    text?: string;
    /** The sentence changes while the page is open: read it out. */
    live?: boolean;
    actions?: Snippet;
    children?: Snippet;
  } = $props();
  const heading = $props.id();
</script>

<section class="topic" {id} aria-labelledby={heading}>
  <div class="line">
    <div class="words">
      <div class="name">
        <svelte:element this={level === 2 ? 'h2' : 'h3'} class="title" id={heading}>{title}</svelte:element>
        {#if state}<StatusPill status={state.status} label={state.label} />{/if}
      </div>
      {#if text}<p role={live ? 'status' : undefined}>{text}</p>{/if}
    </div>
    {#if actions}<div class="actions">{@render actions()}</div>{/if}
  </div>
  {#if children}<div class="more">{@render children()}</div>{/if}
</section>

<style>
  .topic {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-4);
    min-width: 0;
    padding: var(--space-4) var(--inset);
    scroll-margin-top: var(--sticky-offset, var(--space-4));
  }
  :global(.topic) + .topic {
    border-top: 1px solid var(--line);
  }
  .line {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3) var(--space-5);
    min-height: var(--control-height);
  }
  .words {
    display: grid;
    flex: 1 1 320px;
    gap: 2px;
    min-width: 0;
  }
  .name {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 var(--space-3);
  }
  .title {
    font-size: var(--text-base);
    font-weight: var(--weight-semibold);
    letter-spacing: normal;
    line-height: var(--leading-snug);
  }
  p {
    max-width: 72ch;
    color: var(--muted);
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
    overflow-wrap: anywhere;
    text-wrap: pretty;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }
  .more {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-4);
    min-width: 0;
  }
  .more:not(:has(> *)) {
    display: none;
  }
</style>
