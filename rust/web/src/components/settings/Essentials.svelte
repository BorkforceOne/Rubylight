<script lang="ts">
  import { macHost } from '../../lib/platform';
  import type { Snippet } from 'svelte';
  import Banner from '../Banner.svelte';
  import Panel from '../Panel.svelte';
  import PlaceList from '../PlaceList.svelte';
  import WakeRow from './WakeRow.svelte';
  import { cautionPairs, cautionsPending, dismissCautions } from './values';
  import type { ConfigValue } from '../../lib/api';
  import { link } from '../../lib/router.svelte';
  import { groupAnchor, placeOf } from '../../lib/settings-schema';
  import { MAIN_SECTIONS } from '../../lib/schema/main';
  import type { Setting } from '../../lib/settings-types';

  // Settings opens here: four groups of everyday choices. Everything else is in the
  // categories beside it.
  let {
    settings,
    cautions,
    values,
    row,
  }: {
    settings: Setting[];
    /** Settings changed to a value that costs the stream something, and what. */
    cautions: { setting: Setting; text: string }[];
    values: Record<string, ConfigValue>;
    row: Snippet<[Setting]>;
  } = $props();

  const target = (setting: Setting) => `/settings/${placeOf(setting).tab}?setting=${encodeURIComponent(setting.key)}`;

  // Dismissing remembers the costly values shown; only a new one shows the banner again.
  const CAUTIONS_DISMISSED = 'rubylight.settings.cautions-dismissed';
  const pairs = $derived(cautionPairs(cautions, values));
  let dismissed = $state<string[]>(readDismissed());
  function readDismissed(): string[] {
    // A browser that blocks site data throws on localStorage: dismissing then lasts for this visit.
    try {
      const saved: unknown = JSON.parse(localStorage.getItem(CAUTIONS_DISMISSED) ?? '[]');
      return Array.isArray(saved) ? saved.filter((pair): pair is string => typeof pair === 'string') : [];
    } catch {
      return [];
    }
  }
  function dismiss() {
    dismissed = dismissCautions(pairs, dismissed);
    try {
      localStorage.setItem(CAUTIONS_DISMISSED, JSON.stringify(dismissed));
    } catch {
      // Kept for this visit only.
    }
  }
</script>

{#if cautionsPending(pairs, dismissed)}
  <div class="cautions" data-cautions>
    <Banner
      tone="warn"
      title={cautions.length === 1 ? 'A changed setting has a cost or a risk' : `${cautions.length} changed settings have a cost or a risk`}
      ondismiss={dismiss}
    >
      <ul>
        {#each cautions as { setting, text } (setting.key)}
          <li><a href={target(setting)} use:link>{setting.label}</a>: {text}</li>
        {/each}
      </ul>
    </Banner>
  </div>
{/if}

{#each MAIN_SECTIONS as section (section.id)}
  {@const rows = settings.filter((setting) => section.keys.includes(setting.key))}
  {#if rows.length}
    <Panel title={section.title} level={3} flush>
      <div class="list">
        {#each rows as setting (setting.key)}{@render row(setting)}{/each}
      </div>
    </Panel>
  {/if}
{/each}

<Panel flush>
  {#if !macHost}<WakeRow details="/settings/pc#{groupAnchor('Sleep and wake')}" />{/if}
</Panel>

{#if !macHost}
  <Panel title="For one game or device" level={3} flush>
    <PlaceList
      places={[
        { href: '/library', icon: 'library', name: 'Games', about: 'Open a game and choose Edit. The other games keep these settings.' },
        { href: '/devices', icon: 'devices', name: 'Devices', about: 'Open a device and choose Settings. A game’s own settings come first.' },
      ]}
    />
  </Panel>
{/if}

<style>
  .list > :global(.setting + .setting),
  .list > :global(.preset-note + .setting) {
    border-top: 1px solid var(--line);
  }
  .cautions ul {
    display: grid;
    gap: var(--space-1);
    margin: 0;
    padding-inline-start: var(--space-4);
  }
  .cautions a {
    display: inline-flex;
    align-items: center;
    min-width: var(--control-height);
    min-height: var(--control-height);
  }
</style>
