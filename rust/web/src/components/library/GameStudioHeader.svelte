<script lang="ts">
  // The game page's stage: the cover the router morphs from the library, lit by its own art,
  // with the name, where the game comes from, playtime and activity and what to do with it.
  import type { Snippet } from 'svelte';
  import type { App } from '../../lib/api';
  import ArtStage from '../ArtStage.svelte';
  import Badge from '../Badge.svelte';
  import type { StudioFact } from './game-studio';

  let {
    name,
    app,
    src,
    launcher = '',
    status = null,
    facts = [],
    actions,
  }: {
    name: string;
    /** The app with the cover to show, saved or not yet. */
    app?: App;
    /** A chosen cover the host does not serve yet. */
    src?: string;
    /** The launcher that starts it, by name; empty for the user's own programs. */
    launcher?: string;
    status?: 'running' | 'paused' | null;
    facts?: readonly StudioFact[];
    /** Play and reveal the game or stream settings. */
    actions?: Snippet;
  } = $props();
</script>

<header>
  <ArtStage game={{ name, app, src }} linked={false}>
    <p class="source">
      <span>{launcher || 'Your own app'}</span>
      {#if status === 'paused'}<Badge tone="warn">Paused</Badge>{:else if status === 'running'}<Badge tone="live">Running</Badge>{/if}
    </p>
    <h1>{name}</h1>
    {#if facts.length}
      <ul class="facts" aria-label="Game activity">
        {#each facts as fact (fact.text)}<li class={fact.tone}>{fact.text}</li>{/each}
      </ul>
    {/if}
    {#if actions}<div class="actions">{@render actions()}</div>{/if}
  </ArtStage>
</header>

<style>
  .source {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2) var(--space-3);
    color: var(--ink-2);
    font-weight: var(--weight-medium);
  }
  h1 {
    overflow-wrap: anywhere;
    font-size: clamp(var(--text-2xl), 5cqw, var(--text-hero));
  }
  /* One line of facts with a dot between them; a wrapped line starts clean. */
  .facts {
    display: flex;
    flex-wrap: wrap;
    gap: 0 var(--space-4);
    margin: 0;
    padding: 0;
    color: var(--ink-2);
    list-style: none;
  }
  .warn {
    color: var(--warn);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin-block-start: var(--space-3);
  }
</style>
