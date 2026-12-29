<script lang="ts">
  import type { Snippet } from 'svelte';
  import Button from '../Button.svelte';
  import EmptyState from '../EmptyState.svelte';
  import Panel from '../Panel.svelte';
  import type { Setting } from '../../lib/settings-types';
  import type { TabSearchResult } from './settings-page';

  let {
    review,
    listingCustomized,
    pendingCount,
    invalidCount,
    resultCount,
    searching,
    query,
    emptyTitle,
    emptyMessage,
    results,
    isVisible,
    onclose,
    onopentab,
    row,
    otherKeys,
  }: {
    review: 'all' | 'changed' | 'invalid';
    listingCustomized: boolean;
    pendingCount: number;
    invalidCount: number;
    resultCount: number;
    searching: boolean;
    query: string;
    emptyTitle: string;
    emptyMessage: string;
    results: TabSearchResult[];
    isVisible: (setting: Setting) => boolean;
    onclose: () => void;
    onopentab: (id: string) => void;
    row: Snippet<[Setting, boolean]>;
    otherKeys: Snippet<[string[], boolean]>;
  } = $props();
</script>

<div class="results-heading">
  <div>
    <h2>{review === 'invalid' ? 'Review errors' : review === 'changed' ? 'Review changes' : listingCustomized ? 'Customized settings' : 'Search results'}</h2>
    <p class="muted" role="status">
      {#if review !== 'all' && pendingCount === 0}
        No unsaved changes.
      {:else if review === 'invalid' && invalidCount === 0}
        All errors corrected. Review your values, then save your changes.
      {:else}
        {resultCount} {resultCount === 1 ? 'setting' : 'settings'}{searching ? ` matching “${query.trim()}”` : ' across all tabs'}
      {/if}
    </p>
  </div>
  <Button size="sm" onclick={onclose}>Close</Button>
</div>
{#if results.length === 0}
  <Panel>
    <EmptyState icon="search" title={emptyTitle}>
      <p>{emptyMessage}</p>
      {#if searching}
        <!-- The pages that answer most questions, in place of an empty one. -->
        <div class="instead">
          <Button size="sm" href="/troubleshoot">Troubleshoot</Button>
          <Button size="sm" href="/devices">Devices</Button>
          <Button size="sm" href="/help">Help</Button>
        </div>
      {/if}
    </EmptyState>
  </Panel>
{:else}
  {#each results as result (result.tab.id)}
    <Panel title={result.tab.label} flush>
      {#snippet actions()}
        <Button size="sm" variant="ghost" onclick={() => onopentab(result.tab.id)}>
          Open<span class="visually-hidden">{` ${result.tab.label}`}</span>
        </Button>
      {/snippet}
      <div class="rows" class:found={review === 'all'}>
        {#each result.settings as setting (setting)}
          {@render row(setting, !isVisible(setting))}
        {/each}
      </div>
      {#if result.unknown.length}
        {@render otherKeys(result.unknown, false)}
      {/if}
    </Panel>
  {/each}
{/if}

<style>
  .results-heading {
    display: flex;
    justify-content: space-between;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
  }
  .results-heading h2 {
    font-size: var(--text-lg);
  }
  .results-heading p {
    font-size: var(--text-sm);
  }
  .instead {
    display: flex;
    flex-wrap: wrap;
    justify-content: center;
    gap: var(--space-2);
  }
  .rows {
    display: grid;
  }
  /* A search can find hundreds of rows: the browser lays out and draws those near the window. The guess is a
     row's average height, so the scrollbar hardly moves, and gives way to the row's own once it was drawn. A review
     is short, and opening one scrolls to its top, which needs the true heights at once. */
  .found > :global(.setting) {
    content-visibility: auto;
    contain-intrinsic-block-size: auto 150px;
  }
  @media (max-width: 520px) {
    .found > :global(.setting) {
      contain-intrinsic-block-size: auto 200px;
    }
  }
  /* What is drawn that way is cut at the row's edge, which a focus ring near it may cross. */
  .found > :global(.setting:focus-within) {
    content-visibility: visible;
  }
  .rows > :global(.setting + .setting) {
    border-top: 1px solid var(--line);
  }
</style>
