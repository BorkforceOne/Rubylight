<script lang="ts">
  import { settingLink } from '../../lib/quick-switch';
  import type { WorkstationStatus } from '../../lib/workstations';
  import Button from '../Button.svelte';
  import WorkSection from './WorkSection.svelte';

  let { mode, enabled }: { mode: WorkstationStatus['background_mode']; enabled: boolean } = $props();
  const blocked = $derived(mode === 'workstation' && !enabled);
  const label = $derived(mode === 'coop_helper' ? 'Co-op helper' : mode === 'invalid' ? 'Choose a mode'
    : blocked ? 'Workstation unavailable' : 'Workstation');
</script>

{#if mode}
  <WorkSection title="Background games" meta={label} attention={blocked || mode === 'invalid'}>
    <p>
      {#if mode === 'workstation' && enabled}
        Workstation mode requires an isolated Windows session for each background game.
      {:else if mode === 'workstation'}
        Workstation background games are unavailable in this build because Rubylight cannot verify separate game audio and controllers.
        For supported games, select Co-op helper and save.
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
