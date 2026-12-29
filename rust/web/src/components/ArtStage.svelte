<script lang="ts">
  // The stage at the top of a page: the game's own cover on a dark plane lit by the same art.
  // Without a game the product's ruby takes the cover's place. It is the library's cover and
  // nothing else: never a stream frame, never the Windows desktop.
  import type { Snippet } from 'svelte';
  import type { App } from '../lib/api';
  import { link } from '../lib/router.svelte';
  import BrandMark from './BrandMark.svelte';
  import AppCover from './library/AppCover.svelte';
  import { coverPath, coverStyle } from './library/app';

  let {
    game = null,
    linked = true,
    dim = false,
    children,
    footer,
  }: {
    /** `src` shows an image the host does not serve yet: a cover chosen but not saved. */
    game?: { name: string; app?: App | null; src?: string } | null;
    /** The cover leads to the game's page; not on that page itself. */
    linked?: boolean;
    /** Something keeps this PC from streaming: the ruby goes dark. */
    dim?: boolean;
    children: Snippet;
    /** A row across the whole stage, under the words and the cover. */
    footer?: Snippet;
  } = $props();
</script>

{#snippet art({ name, app, src }: { name: string; app?: App | null; src?: string })}
  <AppCover {name} {src} uuid={app?.uuid} path={app ? coverPath(app) : ''} style={app ? coverStyle(app) : ''} />
{/snippet}

<div class="art-stage media-plane" class:has-art={game}>
  <div class="lead">
    {#if game}
      <!-- The cover comes first in the document, so the page transition finds it before its glow. -->
      {#if linked && game.app?.uuid}
        <a class="cover" href={`/library/${encodeURIComponent(game.app.uuid)}`} use:link aria-label="{game.name}: game page">{@render art(game)}</a>
      {:else}
        <span class="cover" aria-hidden="true">{@render art(game)}</span>
      {/if}
      <span class="glow" aria-hidden="true">{@render art(game)}</span>
    {:else}
      <span class="gem" class:dim aria-hidden="true"><BrandMark size={320} /></span>
    {/if}
    <div class="words">{@render children()}</div>
  </div>
  {#if footer}<div class="footer">{@render footer()}</div>{/if}
</div>

<style>
  .art-stage {
    /* Quiet text sits on lit art here, so it steps up one level. */
    --muted: var(--media-ink-2);
    position: relative;
    isolation: isolate;
    overflow: clip;
    border-radius: var(--radius-xl);
    container-type: inline-size;
    min-width: 0;
  }
  .lead {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--space-6);
    padding: var(--space-6) var(--space-7) var(--space-6) var(--space-7);
  }
  .words {
    grid-column: 1;
    grid-row: 1;
    min-width: 0;
    display: grid;
    justify-items: start;
    align-content: center;
    gap: var(--space-3);
    min-height: 264px;
  }
  .cover {
    grid-column: 2;
    grid-row: 1;
    width: clamp(150px, 20cqw, 208px);
    border-radius: var(--radius);
    box-shadow: var(--media-shadow);
    transition: transform var(--duration-base) var(--ease-standard);
  }
  @media (prefers-reduced-motion: no-preference) {
    a.cover:hover {
      transform: scale(1.02);
    }
  }
  /* The light the art throws: the same cover, out of focus, under a wash that keeps the words readable. */
  .glow {
    position: absolute;
    inset: -20% -10%;
    z-index: var(--z-below);
    pointer-events: none;
    filter: blur(56px) saturate(1.4) brightness(0.8);
  }
  .glow :global(.cover) {
    width: 100%;
    height: 100%;
    aspect-ratio: auto;
    border-radius: 0;
    box-shadow: none;
  }
  .art-stage::after {
    content: '';
    position: absolute;
    inset: 0;
    z-index: var(--z-below);
    background: var(--media-stage);
  }
  .gem {
    position: absolute;
    inset-block-start: 50%;
    inset-inline-end: calc(var(--space-7) * -1);
    z-index: var(--z-below);
    transform: translateY(-50%);
    opacity: 0.9;
  }
  .gem.dim {
    filter: grayscale(1);
    opacity: 0.45;
  }
  /* The art is brightest at this corner, so the row brings its own shade. */
  .footer {
    padding: var(--space-4) var(--space-7);
    background: var(--media-scrim);
  }
  @container (max-width: 720px) {
    .lead {
      gap: var(--space-5);
      padding: var(--space-5);
    }
    .words {
      min-height: 200px;
    }
    .cover {
      width: 128px;
    }
    .gem {
      inset-inline-end: calc(var(--space-8) * -2);
    }
    .footer {
      padding-inline: var(--space-5);
    }
  }
  /* A phone has no room beside the words: the art is the top of the stage and fades into them. */
  @container (max-width: 500px) {
    .lead {
      grid-template-columns: minmax(0, 1fr);
      padding: var(--space-5) var(--space-4) var(--space-4);
    }
    .words {
      min-height: 0;
    }
    .art-stage:not(.has-art) .words {
      padding-block-start: calc(var(--space-8) * 2);
    }
    /* The words lie over the cover, which stays a link: only they themselves take the finger. */
    .has-art .words {
      position: relative;
      z-index: var(--z-base);
      padding-block-start: calc(var(--space-8) * 3 + var(--space-4));
      pointer-events: none;
    }
    .has-art .words > :global(*) {
      pointer-events: auto;
    }
    .has-art .cover:focus-visible {
      outline-offset: calc(-1 * var(--space-2));
    }
    .has-art .cover {
      position: absolute;
      inset: 0 0 auto;
      width: 100%;
      height: 280px;
      border-radius: 0;
      box-shadow: none;
      mask-image: linear-gradient(var(--mask-solid) 35%, transparent 90%);
    }
    .art-stage::after {
      background: var(--media-stage-tall);
    }
    .cover :global(.cover) {
      aspect-ratio: auto;
      height: 100%;
      border-radius: 0;
    }
    .cover :global(.cover::after),
    .cover :global(.name) {
      display: none;
    }
    .cover :global(img) {
      object-position: top;
    }
    a.cover:hover {
      transform: none;
    }
    .gem {
      inset-block-start: 0;
      inset-inline-end: 50%;
      transform: translate(50%, -46%);
    }
    .footer {
      padding: var(--space-3) var(--space-4) var(--space-4);
    }
    /* Buttons share the row instead of leaving a ragged edge. */
    .words :global(> :is(.actions, .deck)) {
      width: 100%;
    }
    .words :global(> :is(.actions, .deck) > .button) {
      flex: 1 1 auto;
    }
  }
</style>
