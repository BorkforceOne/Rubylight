<script lang="ts">
  /**
   * Under a "Stream in the background" switch: how games start that way on this PC, or why none can. While the
   * switch is on and none can, the host refuses every start it covers (rubylight#335): this says so, where to
   * change it and how to go back.
   */
  import { backgroundPlace, readBackgroundStart } from '../lib/background-start';
  import { poll } from '../lib/format';
  import { settingLink } from '../lib/quick-switch';
  import { link } from '../lib/router.svelte';
  import Banner from './Banner.svelte';
  import Icon from './Icon.svelte';

  let { host = null, on = false, blocks, again }: {
    /** The host's settings; null until they are read. */
    host?: Readonly<Record<string, unknown>> | null;
    /** The switch above. */
    on?: boolean;
    /** What does not start while it is on. */
    blocks?: string;
    /** Reads `host` anew. */
    again?: () => Promise<unknown> | void;
  } = $props();

  const start = $derived(readBackgroundStart(host?.background_start));
  const place = $derived(backgroundPlace(start?.closed));

  // The check of a host that has just started ends by itself, so the switch opens by itself too.
  const checking = $derived(start?.closed === 'checking');
  $effect(() => (checking && again ? poll(again, 5000) : undefined));
</script>

{#snippet mode()}<a href={settingLink('background_mode')} use:link>Background game mode</a>{/snippet}
{#snippet where()}
  {#if place.guide}
    <a class="guide" href={place.href} target="_blank" rel="noreferrer">{place.label}<Icon name="external" size={14} /></a>
  {:else}
    <a href={place.href} use:link>{place.label}</a>
  {/if}
{/snippet}

{#if start?.open === false}
  {#if on}
    <Banner tone="warn" title={blocks} live>
      <p>{start.reason}</p>
      <p>To stream as usual, turn this off. {@render where()}</p>
    </Banner>
  {:else}
    <p class="note">{start.reason} {@render where()}</p>
  {/if}
{:else if start && host?.background_mode === 'coop_helper'}
  <p class="note">
    The co-op helper runs these games. It works with the games it supports, with controllers only, and blocks games
    with anti-cheat. Everything else stays closed while this is on.
  </p>
{:else if start}
  <p class="note">
    Workstation runs these games, each in a Windows session of its own. The device alone gets the game’s picture, its
    stereo sound and one controller; keyboard, mouse and touch don’t reach the game. One device can play at a time, with
    Nightjar, and not while Workstation Mode is in use. A controller that is connected to this PC or used in another
    stream keeps the game from starting, and connecting one later ends it. The library entry has to start the game’s own
    .exe without extra options, and games with anti-cheat stay closed. So does everything else while this is on.
  </p>
{:else}
  <p class="note">
    {@render mode()} decides how these games run. Workstation gives a game a Windows session of its own, with its own
    sound and one controller, once Games in the background is on in the Workstation setup. For that, this PC needs
    Windows Pro, Education or Enterprise. Co-op helper runs the games it supports, also on Windows Home. Neither runs
    games with anti-cheat.
  </p>
{/if}

<style>
  .note {
    max-width: 70ch;
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: 1.45;
  }
  .guide {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
  }
</style>
