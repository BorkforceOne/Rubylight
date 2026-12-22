<script lang="ts">
  import { api } from '../../lib/api';
  import { initials } from '../../lib/initials';
  import { coverVersion } from './app';
  import {
    generateCoverDataUrl,
    resolveCoverStyle,
    type CoverOrientation,
    type CoverStyle,
  } from './cover-generator';

  let {
    name,
    uuid,
    path = '',
    src: override,
    alt = '',
    style = '',
    orientation = 'portrait',
  }: {
    name: string;
    uuid?: string;
    /** The app's 'image-path'; empty means no cover. */
    path?: string;
    /** Show this image instead of the host's copy (an unsaved choice). */
    src?: string;
    alt?: string;
    /** The cut of a generated cover; empty or 'auto' picks the title's own. */
    style?: CoverStyle | 'auto' | '';
    /** Portrait (2:3) or landscape (16:9) tile aspect ratio. */
    orientation?: CoverOrientation;
  } = $props();

  const src = $derived(override || (uuid && path ? api.apps.coverUrl(uuid, coverVersion(path)) : ''));
  let broken = $state('');
  const cut = $derived(resolveCoverStyle(name, style));
  const generated = $derived(generateCoverDataUrl({ name, style, orientation }));
</script>

<!-- data-cover: the router morphs the cover of the game a navigation enters or leaves (lib/router.svelte.ts). -->
{#if src && broken !== src}
  <div class="cover" class:landscape={orientation === 'landscape'} data-cover={uuid}>
    <img {src} {alt} loading="lazy" draggable="false" onerror={() => (broken = src)} />
  </div>
{:else}
  <!-- No art: a drawn stone with the name on it, the same one for the same title. -->
  <div
    class="cover blank {cut}"
    class:landscape={orientation === 'landscape'}
    data-cover={uuid}
    data-cover-style={cut}
    data-orientation={orientation}
  >
    <img src={generated} {alt} draggable="false" />
    {#if cut === 'monogram'}<span class="letters" aria-hidden="true">{initials(name)}</span>{/if}
    <span class="name" aria-hidden="true">{name}</span>
  </div>
{/if}

<style>
  .cover {
    position: relative;
    container-type: inline-size;
    aspect-ratio: 2 / 3;
    width: 100%;
    overflow: hidden;
    border-radius: var(--radius);
    background: var(--sunken);
  }
  .cover.landscape {
    aspect-ratio: 16 / 9;
  }
  /* Dark art would melt into a dark page without an edge. */
  .cover::after {
    content: '';
    position: absolute;
    inset: 0;
    border-radius: inherit;
    box-shadow: var(--ring-art);
  }
  img {
    width: 100%;
    height: 100%;
    object-fit: cover;
    display: block;
    user-select: none;
  }
  /* The words scale with the cover. On a thumbnail they would be noise, so it is only the stone. */
  .name,
  .letters {
    position: absolute;
    inset-inline: 9cqw;
    color: var(--media-ink);
    font-family: var(--font-display);
    letter-spacing: var(--tracking-display);
  }
  .name {
    inset-block-end: 8cqw;
    display: -webkit-box;
    overflow: hidden;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 3;
    line-clamp: 3;
    font-size: 12.5cqw;
    font-weight: var(--weight-bold);
    line-height: var(--leading-tight);
    overflow-wrap: break-word;
    text-wrap: balance;
  }
  .editorial .name {
    inset-block: 9cqw auto;
    -webkit-line-clamp: 5;
    line-clamp: 5;
    font-size: 16cqw;
    text-wrap: wrap;
  }
  .letters {
    inset-block-start: 4cqw;
    font-size: 46cqw;
    font-weight: 800;
    line-height: 1;
    opacity: 0.92;
  }
  .landscape .name {
    font-size: 7cqw;
    inset-inline: 6cqw;
    inset-block-end: 5cqw;
  }
  .landscape.editorial .name {
    inset-block: 6cqw auto;
    font-size: 9cqw;
  }
  .landscape .letters {
    inset-inline: 6cqw;
    font-size: 28cqw;
  }
  @container (max-width: 90px) {
    .name,
    .letters {
      display: none;
    }
  }
</style>
