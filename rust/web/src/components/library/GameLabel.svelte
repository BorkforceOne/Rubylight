<script lang="ts">
  // A game in a list of sessions or clips: its cover at row size, its name and a line under it.
  import type { Snippet } from 'svelte';
  import type { App } from '../../lib/api';
  import AppCover from './AppCover.svelte';
  import { coverPath, coverStyle } from './app';

  let {
    name,
    apps,
    children,
  }: {
    name: string;
    /** The library, for the game's own cover; a game that left it keeps the drawn one. */
    apps: readonly App[] | null;
    /** The line under the name. */
    children: Snippet;
  } = $props();

  const app = $derived(apps?.find((entry) => entry.name === name));
</script>

<div class="game">
  <span class="cover"><AppCover {name} uuid={app?.uuid} path={app ? coverPath(app) : ''} style={app ? coverStyle(app) : ''} /></span>
  <span class="words">
    <strong>{name}</strong>
    <span class="line">{@render children()}</span>
  </span>
</div>

<style>
  .game {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-width: 0;
  }
  .cover {
    --radius: var(--radius-xs);
    flex: none;
    width: 36px;
  }
  .words {
    display: grid;
    min-width: 0;
    line-height: var(--leading-snug);
  }
  strong {
    font-weight: var(--weight-semibold);
    overflow-wrap: anywhere;
  }
  .line {
    color: var(--muted);
    font-size: var(--text-xs);
  }
</style>
