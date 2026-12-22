<script lang="ts">
  // The pages before the console: sign in, first setup, no connection, an invite. One column of words, and
  // with `art` the product's own stone beside it where there is room.
  import type { Snippet } from 'svelte';
  import BrandMark from './BrandMark.svelte';
  import { brandStone } from './library/cover-generator';

  let { children, art = false, nested = false }: {
    children: Snippet;
    art?: boolean;
    /** Inside a page that has its own <main> (an invite). */
    nested?: boolean;
  } = $props();
  const stone = brandStone();
</script>

<svelte:element this={nested ? 'div' : 'main'} class="auth" class:split={art}>
  {#if art}<img class="art" src={stone} alt="" draggable="false" />{/if}
  <div class="brand"><BrandMark /><span>Rubylight</span></div>
  <div class="column">{@render children()}</div>
</svelte:element>

<style>
  .auth {
    display: grid;
    grid-template-columns: minmax(0, 380px);
    align-content: center;
    justify-content: center;
    gap: var(--space-6);
    min-height: 100vh;
    min-height: 100dvh;
    padding: var(--space-5) var(--space-4);
  }
  .art {
    display: none;
  }
  .brand {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    font-size: var(--text-lg);
    font-weight: var(--weight-bold);
    letter-spacing: var(--tracking-tight);
  }
  .column {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-5);
    min-width: 0;
  }
  .column > :global(form) {
    display: grid;
    gap: var(--space-4);
  }
  .column > :global(form > .button) {
    width: 100%;
  }
  .column :global(.remember) {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-height: var(--control-height);
    font-size: var(--text-sm);
    cursor: pointer;
  }
  .column :global(h1 + p) {
    margin-top: var(--space-2);
    color: var(--ink-2);
    line-height: var(--leading-snug);
    text-wrap: pretty;
  }
  /* A short phone keeps the first button on the screen. */
  @media (max-width: 899px) and (max-height: 820px) {
    .auth {
      align-content: start;
      gap: var(--space-4);
    }
    .column,
    .column > :global(form) {
      gap: var(--space-3);
    }
  }
  @media (min-width: 900px) {
    .split {
      grid-template: 1fr auto / minmax(0, 1.15fr) minmax(0, 1fr);
      align-content: stretch;
      justify-content: stretch;
      gap: 0;
      padding: var(--space-4);
    }
    .split .art {
      display: block;
      grid-area: 1 / 1 / 3 / 2;
      width: 100%;
      height: calc(100vh - 2 * var(--space-4));
      height: calc(100dvh - 2 * var(--space-4));
      border-radius: var(--radius-xl);
      object-fit: cover;
    }
    .split .brand {
      z-index: var(--z-base);
      grid-area: 2 / 1;
      padding: var(--space-6);
      color: var(--media-ink);
    }
    .split .column {
      grid-area: 1 / 2 / 3 / 3;
      place-self: center;
      width: min(380px, 100%);
      padding-block: var(--space-5);
    }
  }
</style>
