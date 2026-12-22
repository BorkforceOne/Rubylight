<script lang="ts">
  import type { Snippet } from 'svelte';
  import Icon, { type IconName } from './Icon.svelte';

  let { icon, title, children }: { icon: IconName; title: string; children?: Snippet } = $props();
</script>

<div class="empty">
  <span class="icon"><Icon name={icon} size={28} /></span>
  <h3>{title}</h3>
  {#if children}<div class="body">{@render children()}</div>{/if}
</div>

<style>
  .empty {
    display: grid;
    justify-items: center;
    text-align: center;
    gap: var(--space-2);
    padding: var(--space-7) var(--space-5);
    color: var(--muted);
  }
  .icon {
    display: grid;
    place-items: center;
    margin-bottom: var(--space-1);
    color: var(--muted);
  }
  h3 {
    color: var(--ink);
    font-size: var(--text-lg);
    text-wrap: balance;
  }
  .body {
    max-width: 52ch;
    font-size: var(--text-sm);
    display: grid;
    gap: var(--space-4);
    justify-items: center;
    text-wrap: pretty;
  }
</style>
