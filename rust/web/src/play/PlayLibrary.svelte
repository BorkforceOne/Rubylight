<script lang="ts">
  // The games as covers a couch can read. The title over them is the one the focus is on. Buttons
  // stay in library order, so arrows, a remote and a pad all follow the same grid.
  import Cover from '../components/library/Cover.svelte';
  import type { AppEntry } from '../lib/webrtc/client';

  let {
    apps,
    covers,
    loading,
    onstart,
  }: {
    apps: readonly AppEntry[];
    /** Covers loaded so far, by app id, as `data:` URLs. */
    covers: Readonly<Record<string, string>>;
    loading: boolean;
    onstart: (app: AppEntry, gesture?: boolean) => void;
  } = $props();

  /** The tile with the focus or under the pointer; the first game until one has it. */
  let focusedId = $state('');
  const focused = $derived(apps.find((app) => app.id === focusedId) ?? apps[0]);
</script>

<section class="library" aria-label="Games">
  <header class="now">
    {#if loading}
      <p class="state" role="status">Loading games…</p>
    {:else if !focused}
      <h1>No games yet</h1>
      <p class="state">Add them in the Rubylight console on your PC.</p>
    {:else}
      <p class="state" class:running={focused.running}>
        {#if focused.running}<span class="dot" aria-hidden="true"></span>Running on the PC{:else}Ready to play{/if}
      </p>
      <h1>{focused.title}</h1>
    {/if}
  </header>
  <ul class="grid">
    {#each apps as app (app.id)}
      <li>
        <button
          class="tile"
          data-nav
          aria-label={app.running ? `${app.title}, running` : app.title}
          onclick={(event) => onstart(app, event.isTrusted)}
          onfocus={() => (focusedId = app.id)}
          onpointerenter={() => (focusedId = app.id)}
        >
          <span class="art"><Cover name={app.title} src={covers[app.id] ?? ''} /></span>
          <span class="title" aria-hidden="true">{app.title}</span>
          {#if app.running}<span class="state running" aria-hidden="true"><span class="dot"></span>Running</span>{/if}
        </button>
      </li>
    {/each}
  </ul>
</section>

<style>
  .library {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 1.4em;
    min-width: 0;
  }
  .now {
    display: grid;
    align-content: end;
    gap: 0.2em;
    min-height: 4em;
  }
  h1 {
    margin: 0;
    overflow: hidden;
    padding-block-end: 0.06em;
    font-size: 2.8em;
    letter-spacing: var(--tracking-display);
    line-height: var(--leading-tight);
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .state {
    display: flex;
    align-items: center;
    gap: 0.5em;
    margin: 0;
    color: var(--media-idle);
    font-size: 0.8em;
    font-weight: var(--weight-semibold);
  }
  .running {
    color: var(--media-ok);
  }
  .dot {
    flex: none;
    width: 0.55em;
    height: 0.55em;
    border-radius: 50%;
    background: var(--media-ok);
  }
  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 8.2em), 1fr));
    gap: 1.4em 1.1em;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .tile {
    display: grid;
    align-content: start;
    gap: 0.55em;
    width: 100%;
    height: 100%;
    padding: 0;
    border: 0;
    background: none;
    color: var(--media-ink-2);
    font: inherit;
    text-align: start;
    cursor: pointer;
  }
  .art {
    display: block;
    border-radius: var(--radius);
    transition: transform var(--duration-fast) var(--ease-standard);
  }
  .title {
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    font-size: 0.85em;
    font-weight: var(--weight-semibold);
    line-height: var(--leading-snug);
    overflow-wrap: anywhere;
  }
  .tile .state {
    margin-top: -0.35em;
    font-size: 0.7em;
  }
  .tile:hover,
  .tile:focus {
    color: var(--media-ink);
  }
  .tile:focus {
    outline: none;
  }
  .tile:focus .art {
    outline: 4px solid var(--media-focus);
    outline-offset: 4px;
  }
  @media (prefers-reduced-motion: no-preference) {
    .tile:focus .art {
      transform: scale(1.03);
    }
  }
  @media (max-width: 600px) {
    h1 {
      font-size: 1.7em;
    }
    .grid {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: 1.3em 0.8em;
    }
  }
</style>
