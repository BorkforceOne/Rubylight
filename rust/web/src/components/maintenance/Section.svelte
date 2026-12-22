<script lang="ts">
  /** A part of a page whose panels carry their own titles: a name for screen readers and an address for links. */
  import type { Snippet } from 'svelte';

  let { title, anchor, children }: { title: string; anchor?: string; children: Snippet } = $props();
  const id = $props.id();
</script>

<section id={anchor} aria-labelledby={id}>
  <h2 {id} class="visually-hidden">{title}</h2>
  {@render children()}
</section>

<style>
  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-4);
    min-width: 0;
    scroll-margin-top: var(--sticky-offset, var(--space-4));
  }
</style>
