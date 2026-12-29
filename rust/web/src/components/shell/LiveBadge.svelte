<script lang="ts">
  /**
   * What plays now, in the shell: a card above the PC in the rail that links to Home's live stage,
   * or just its beating dot on Home in the phone's tab bar.
   */
  import Icon from '../Icon.svelte';
  import { liveMark } from '../../lib/design/live';
  import { link } from '../../lib/router.svelte';
  import type { LiveBadge } from '../../lib/shell';

  interface Props {
    badge: LiveBadge;
    /** Only the dot: for the phone's tab bar, where the card has no room. */
    dot?: boolean;
  }
  let { badge, dot = false }: Props = $props();
</script>

{#if dot}
  <span class="live-dot lone" class:streaming={badge.streaming} class:live-mark={badge.streaming} use:liveMark={badge.streaming} title={badge.title}></span>
{:else}
  <a class="live-badge" class:streaming={badge.streaming} href="/" use:link title={badge.title}>
    <span class="mark" aria-hidden="true"><span class="live-dot" class:streaming={badge.streaming} class:live-mark={badge.streaming} use:liveMark={badge.streaming}></span></span>
    <span class="what">{badge.label}</span>
    <Icon name="chevron" size={16} />
  </a>
{/if}

<style>
  .live-badge {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-height: calc(var(--control-height) + var(--space-1));
    min-width: 0;
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius);
    background: var(--panel);
    box-shadow: var(--edge), var(--shadow);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    line-height: var(--leading-snug);
    text-decoration: none;
    transition: background-color var(--duration-fast);
    animation: console-fade var(--duration-base) var(--ease-enter);
  }
  .live-badge:hover {
    background: var(--sunken);
  }
  /* The dot stands in the rail's column of icons, the words in its column of names. */
  .mark {
    flex: none;
    display: grid;
    place-items: center;
    width: 20px;
  }
  .live-badge > :global(svg) {
    flex: none;
    color: var(--muted);
    transition: color var(--duration-fast);
  }
  .live-badge:hover > :global(svg) {
    color: var(--ink);
  }
  /* Two lines of a long title, then an ellipsis; the tooltip has it in full. */
  .what {
    flex: 1;
    min-width: 0;
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
  }
  .live-dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--muted);
  }
  .live-dot.streaming {
    background: var(--live);
  }
  .lone {
    margin-inline-start: auto;
  }
</style>
