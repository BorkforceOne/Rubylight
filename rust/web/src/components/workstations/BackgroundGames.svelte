<script lang="ts">
  import { settingLink } from '../../lib/quick-switch';
  import type { WorkstationStatus } from '../../lib/workstations';
  import Button from '../Button.svelte';
  import WorkSection from './WorkSection.svelte';

  let { mode }: { mode: WorkstationStatus['background_mode'] } = $props();
  // No Work provider can keep a game's sound and controllers apart yet (`Services::games`), so the
  // host refuses these games whether Workstation Mode is on or not.
  const label = $derived(mode === 'coop_helper' ? 'Co-op helper' : mode === 'invalid' ? 'Choose a mode'
    : 'Not with Workstation yet');
</script>

{#if mode}
  <WorkSection title="Background games" meta={label} attention={mode === 'invalid'}>
    <p>
      {#if mode === 'workstation'}
        Games can’t play in the background in this mode: Rubylight can’t confirm separate game audio and controllers.
        For supported games, choose Co-op helper and save.
      {:else if mode === 'coop_helper'}
        You selected Co-op helper for supported background games on this PC.
      {:else}
        Choose a valid mode and save before starting a background game.
      {/if}
    </p>
    <Button size="sm" href={settingLink('background_mode')}>Background game mode</Button>
  </WorkSection>
{/if}

<style>
  p { max-width: 70ch; margin-bottom: var(--space-4); color: var(--ink-2); font-size: var(--text-sm); }
</style>
