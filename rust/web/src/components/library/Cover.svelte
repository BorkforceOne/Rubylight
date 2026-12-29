<script lang="ts">
  /**
   * A game's cover: its art, or a drawn stone with the name on it when there is none. It knows no
   * host, so the players use it too; the console's AppCover adds where the art comes from.
   */
  import { initials } from '../../lib/initials';
  import { generateCoverDataUrl, resolveCoverStyle, type CoverStyle } from './cover-generator';

  let {
    name,
    uuid,
    src = '',
    alt = '',
    style = '',
  }: {
    name: string;
    uuid?: string;
    /** The art; empty, or art that does not load, draws the stone. */
    src?: string;
    alt?: string;
    /** The cut of a generated cover; empty or 'auto' picks the title's own. */
    style?: CoverStyle | 'auto' | '';
  } = $props();

  let broken = $state('');
  const cut = $derived(resolveCoverStyle(name, style));
  const generated = $derived(generateCoverDataUrl({ name, style }));
  /** The letters of the longest part that cannot wrap: the words shrink until it fits. Chinese, Japanese and Korean wrap anywhere. */
  const longest = $derived(Math.max(1, ...name.split(/\s+|(?<=[-/])/).map(
    (part) => part.replace(/[\p{sc=Han}\p{sc=Hiragana}\p{sc=Katakana}\p{sc=Hangul}]/gu, '').length)));
</script>

<!-- data-cover: the router morphs the cover of the game a navigation enters or leaves (lib/router.svelte.ts). -->
{#if src && broken !== src}
  <div class="cover" data-cover={uuid}>
    <img {src} {alt} loading="lazy" draggable="false" onerror={() => (broken = src)} />
  </div>
{:else}
  <!-- No art: a drawn stone with the name on it, the same one for the same title. -->
  <div
    class="cover blank {cut}"

    data-cover={uuid}
    data-cover-style={cut}
    style:--longest={longest}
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
    font-size: clamp(8.5cqw, 148cqw / var(--longest), 12.5cqw);
    font-weight: var(--weight-bold);
    line-height: var(--leading-tight);
    overflow-wrap: break-word;
    text-wrap: balance;
  }
  .editorial .name {
    inset-block: 9cqw auto;
    -webkit-line-clamp: 5;
    line-clamp: 5;
    font-size: clamp(8.5cqw, 148cqw / var(--longest), 16cqw);
    text-wrap: wrap;
  }
  .letters {
    inset-block-start: 4cqw;
    font-size: 46cqw;
    font-weight: 800;
    line-height: 1;
    opacity: 0.92;
  }
  @container (max-width: 90px) {
    .name,
    .letters {
      display: none;
    }
  }
</style>
