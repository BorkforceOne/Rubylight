<script module lang="ts">
  type HostSettings = Readonly<Record<string, unknown>> | null | undefined;

  /**
   * Whether the switch above can't be turned on: this PC's background game mode runs no games, so every normal start
   * would be refused too. A switch that is saved as on moves freely until the change is saved, and it stays usable
   * while the host's settings are unknown.
   */
  export function backgroundSwitchLocked(host: HostSettings, saved: boolean, on: boolean): boolean {
    return !saved && !on && !!host && host.background_mode !== 'coop_helper';
  }
</script>

<script lang="ts">
  /**
   * Under a "Stream in the background" switch: whether games start that way on this PC. Workstation, the default
   * background game mode, can't run games yet, so the host refuses every start the switch covers (rubylight#335):
   * while it is on, this says so and how to go back.
   */
  import { settingLink } from '../lib/quick-switch';
  import { link } from '../lib/router.svelte';
  import Banner from './Banner.svelte';

  let { host = null, on = false, blocks }: {
    /** The host's settings; null until they are read. */
    host?: Readonly<Record<string, unknown>> | null;
    /** The switch above. */
    on?: boolean;
    /** What does not start while it is on. */
    blocks?: string;
  } = $props();

  const helper = $derived(host?.background_mode === 'coop_helper');
</script>

{#snippet mode()}<a href={settingLink('background_mode')} use:link>Background game mode</a>{/snippet}

{#if helper}
  <p class="note">
    The co-op helper runs these games. It works with the games it supports, with controllers only, and blocks games
    with anti-cheat. Everything else stays closed while this is on.
  </p>
{:else if host && on}
  <Banner tone="warn" title={blocks} live>
    Workstation is chosen as {@render mode()}, and it can’t run games yet. Choose Co-op helper there, or turn this off to
    stream as usual.
  </Banner>
{:else}
  <p class="note">
    To play this way, choose Co-op helper in {@render mode()} and save. It works with the games it supports, with
    controllers only, and blocks games with anti-cheat. With Workstation, the game stays closed: Rubylight can’t keep its
    sound and controllers separate from this PC’s own yet.
  </p>
{/if}

<style>
  .note {
    max-width: 70ch;
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: 1.45;
  }
</style>
