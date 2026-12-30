<script lang="ts">
  import FailureText from '../components/FailureText.svelte';
  import { onDestroy, onMount } from 'svelte';
  import Button from '../components/Button.svelte';
  import PageHeader from '../components/PageHeader.svelte';
  import Disclosure from '../components/Disclosure.svelte';
  import EmptyState from '../components/EmptyState.svelte';
  import Icon from '../components/Icon.svelte';
  import SearchField from '../components/SearchField.svelte';
  import { gameTitleMatcher } from '../components/library/selection.svelte';
  import AppCover from '../components/library/AppCover.svelte';
  import { api, type DiscoveredGame, type LibraryDiscovery, type LibraryImportResult } from '../lib/api';
  import { returnFocus } from '../lib/design/focus';
  import { windowsHost } from '../lib/platform';
  import { link } from '../lib/router.svelte';

  let catalog = $state<LibraryDiscovery | null>(null);
  let scanning = $state(false);
  let importing = $state(false);
  let error = $state('');
  let search = $state('');
  let source = $state('all');
  /** Games the library has are left out until asked for: nothing can be done with them here. */
  let showAdded = $state(false);
  let selected = $state<string[]>([]);
  let results = $state<LibraryImportResult[]>([]);
  const key = (game: { source: string; id: string }) => JSON.stringify([game.source, game.id]);
  const canAdd = (game: DiscoveredGame) => !game.already_added && !game.unavailable_reason;
  const alreadyAdded = $derived((catalog?.games ?? []).filter((game) => game.already_added).length);
  const hasFilters = $derived(Boolean(search.trim()) || source !== 'all');
  const matchesTitle = $derived(gameTitleMatcher(search));
  const matching = $derived(
    (catalog?.games ?? []).filter(
      (game) =>
        (source === 'all' || game.source === source) &&
        matchesTitle(game.name),
    ),
  );
  const visible = $derived(showAdded ? matching : matching.filter((game) => !game.already_added));
  const selectedSet = $derived(new Set(selected));
  const sourceNames = $derived(new Map((catalog?.sources ?? []).map((item) => [item.source, item.name])));
  const sourceCounts = $derived.by(() => {
    const counts = new Map<string, number>();
    for (const game of catalog?.games ?? []) counts.set(game.source, (counts.get(game.source) ?? 0) + 1);
    return counts;
  });
  const selectable = $derived(visible.filter(canAdd));
  const allSelected = $derived(selectable.length > 0 && selectable.every((game) => selectedSet.has(key(game))));
  const someSelected = $derived(selectable.some((game) => selectedSet.has(key(game))));
  /** The select-all box, showing the in-between state while only some shown games are chosen. */
  let selectAllBox = $state<HTMLInputElement>();
  $effect(() => {
    if (selectAllBox) selectAllBox.indeterminate = someSelected && !allSelected;
  });
  const added = $derived(results.filter((result) => result.result === 'added').length);
  const existing = $derived(results.filter((result) => result.result === 'already_present').length);
  const failures = $derived(results.filter((result) => result.result === 'failed'));
  const scanned = $derived((catalog?.sources ?? []).filter((launcher) => launcher.state !== 'disabled'));
  function sourceState(launcher: LibraryDiscovery['sources'][number]): string {
    const count = sourceCounts.get(launcher.source) ?? 0;
    if (launcher.state === 'disabled') {
      if (launcher.source === 'local') return 'No game folders chosen';
      if (launcher.source === 'rom') return 'No ROM folders configured';
      return 'Turned off';
    }
    if (launcher.state === 'error') return 'Scan incomplete';
    if (launcher.state === 'unavailable') return 'Not installed on this PC';
    return count ? count + ' installed' : 'No installed games';
  }

  function clearFilters() {
    search = '';
    source = 'all';
  }

  /** Where the keyboard goes on when the pressed button leaves with what it did. */
  let page = $state<HTMLElement>();
  let cleared = false;
  /** On a touch screen the field would only call up the keyboard over the games. */
  const searchField = () =>
    page?.querySelector<HTMLElement>(matchMedia('(pointer: coarse)').matches ? '.games input:enabled' : '.search input');
  const afterBar = () => (cleared ? searchField() : page?.querySelector<HTMLElement>('.result'));

  let alive = true;
  let scanSeq = 0;

  async function scan() {
    if (scanning || importing) return;
    const seq = ++scanSeq;
    scanning = true;
    error = '';
    results = [];
    try {
      const next = await api.library.discovery();
      if (!alive || seq !== scanSeq) return;
      catalog = next;
      const addableKeys = new Set(next.games.filter(canAdd).map(key));
      selected = selected.filter((id) => addableKeys.has(id));
    } catch (reason) {
      if (!alive || seq !== scanSeq) return;
      error = reason instanceof Error ? reason.message : String(reason);
      catalog = null;
      selected = [];
    } finally {
      if (alive && seq === scanSeq) scanning = false;
    }
  }
  function toggle(game: DiscoveredGame, checked: boolean) {
    const id = key(game);
    selected = checked ? (selectedSet.has(id) ? selected : [...selected, id]) : selected.filter((item) => item !== id);
  }
  function toggleVisible(checked: boolean) {
    const ids = new Set(selectable.map(key));
    selected = checked ? [...new Set([...selected, ...ids])] : selected.filter((id) => !ids.has(id));
  }
  async function importGames() {
    if (!catalog || importing || scanning || !selected.length) return;
    importing = true;
    cleared = false;
    error = '';
    results = [];
    try {
      const picked = new Set(selected);
      const reply = await api.library.import(
        catalog.games.filter((game) => picked.has(key(game))).map(({ source, id }) => ({ source, id })),
      );
      if (!alive) return;
      results = reply.results;
      const complete = new Set(results.filter((result) => result.result !== 'failed').map(key));
      catalog = {
        ...catalog,
        games: catalog.games.map((game) => (complete.has(key(game)) ? { ...game, already_added: true } : game)),
      };
      selected = selected.filter((id) => !complete.has(id));
    } catch (reason) {
      if (!alive) return;
      error = reason instanceof Error ? reason.message : String(reason);
    } finally {
      if (alive) importing = false;
    }
  }
  onMount(() => {
    void scan();
  });
  onDestroy(() => {
    alive = false;
  });
</script>

<div class="page" bind:this={page}>
  <a class="back" href="/library" use:link><span class="back-icon"><Icon name="chevron" size={16} /></span>Games</a>
  <PageHeader title="Add games" subtitle="Pick from what is installed on this PC.">
    {#snippet actions()}
      <Button icon="refresh" onclick={scan} disabled={scanning || importing} busy={scanning}>Scan again</Button>
      <Button href="/library/new">Choose a program</Button>
      {#if windowsHost}<Button href="/library/new?pair=games">Two games on one TV</Button>{/if}
    {/snippet}
  </PageHeader>

  <div class="toolbar">
    <div class="search"><SearchField label="Search games" placeholder="Search installed games" bind:value={search} /></div>
    <select class="select" aria-label="Launcher" bind:value={source}>
      <option value="all">All launchers</option>
      {#each scanned as launcher (launcher.source)}<option value={launcher.source}>{launcher.name}</option>{/each}
    </select>
  </div>

  {#if scanning}<p class="scanning muted" role="status"><span class="spinner" aria-hidden="true"></span>Looking for games installed on this PC…</p>{/if}
  {#if error}<div class="notice danger" role="alert"><FailureText title="Could not update the game list." detail={error} /></div>{/if}
  {#if results.length}
    <div class="notice result" role="status" tabindex="-1">
      <div>
        <p>{added} {added === 1 ? 'game' : 'games'} added.{existing ? ' ' + existing + ' already in your library.' : ''}</p>
        {#each failures as result (key(result))}
          {@const game = catalog?.games.find((game) => key(game) === key(result))?.name ?? result.id}
          <div class="error"><FailureText title={`Could not add ${game}.`} detail={result.error ?? undefined} /></div>
        {/each}
      </div>
      {#if added || existing}<Button size="sm" href="/library">Go to Games</Button>{/if}
    </div>
  {/if}

  {#if catalog && !scanning}
    {#if selectable.length || alreadyAdded}
      <div class="summary">
        {#if selectable.length}
          <label class="select-all">
            <input
              type="checkbox"
              bind:this={selectAllBox}
              checked={allSelected}
              disabled={importing}
              onchange={(event) => toggleVisible(event.currentTarget.checked)}
            />
            <span>Select all {selectable.length}</span>
          </label>
        {/if}
        {#if alreadyAdded}
          <button type="button" class="known" onclick={() => (showAdded = !showAdded)}>
            {showAdded ? 'Hide' : 'Show'} the {alreadyAdded} you already have
          </button>
        {/if}
      </div>
    {/if}
    {#if visible.length}
      <ul class="games" aria-label="Installed games">
        {#each visible as game (key(game))}
          {@const isPicked = selectedSet.has(key(game))}
          {@const sourceName = sourceNames.get(game.source) ?? game.source}
          <li>
            <label class="game" class:picked={isPicked} class:off={!canAdd(game)}>
              <span class="art"><AppCover name={game.name} uuid={game.uuid} path={game.has_cover ? 'installed' : ''} /></span>
              <span class="title">
                <span class="name">{game.name}</span>
                <span class="note">{sourceName}{game.already_added ? ', in your games' : ''}</span>
                {#if game.unavailable_reason}<span class="note why">{game.unavailable_reason}</span>{/if}
              </span>
              {#if !game.already_added}
                <input
                  class="tick"
                  type="checkbox"
                  aria-label={'Add ' + game.name + ' from ' + sourceName}
                  checked={isPicked}
                  disabled={!canAdd(game) || importing}
                  onchange={(event) => toggle(game, event.currentTarget.checked)}
                />
              {/if}
            </label>
          </li>
        {/each}
      </ul>
    {:else if hasFilters && matching.length}
      <EmptyState icon="check" title={matching.length === 1 ? `You already have ${matching[0]!.name}` : `You already have all ${matching.length} of these`}>
        <p>Games in your library are left out here.</p>
        <span use:returnFocus={() => page?.querySelector<HTMLElement>('.known')}><Button onclick={() => (showAdded = true)}>Show {matching.length === 1 ? 'it' : 'them'}</Button></span>
      </EmptyState>
    {:else if hasFilters}
      <EmptyState icon="search" title="No matching games">
        <p>Try another name or launcher.</p>
        <span use:returnFocus={searchField}><Button onclick={clearFilters}>Clear filters</Button></span>
      </EmptyState>
    {:else if alreadyAdded}
      <EmptyState icon="check" title="Every installed game is in your library">
        <p>Install another one in its launcher and scan again, or add a program yourself.</p>
      </EmptyState>
    {:else}
      <EmptyState icon="library" title="No installed games found">
        <p>Install a game in its launcher and scan again, or add a program or the desktop yourself.</p>
      </EmptyState>
    {/if}

    <div class="reported"><Disclosure
      title="What each launcher reported"
      level={2}
      flush
      open={catalog.sources.some((launcher) => launcher.state === 'error')}
    >
      <ul class="sources">
        {#each catalog.sources as launcher (launcher.source)}
          <li>
            <strong>{launcher.name}</strong><span class:warn={launcher.state === 'error'}>{sourceState(launcher)}</span>
            {#if launcher.errors.length}<div class="error"><FailureText detail={launcher.errors.join('\n')} /></div>{/if}
          </li>
        {/each}
      </ul>
    </Disclosure></div>
    <p class="muted source-help">
      Launchers can add every installed game by themselves. Turn them on in <a href="/library" use:link>Games</a>, and choose game folders in <a href="/settings/games#game-folders" use:link>Settings</a>.
    </p>
  {/if}

  {#if selected.length}
    <div class="import-bar" role="group" aria-label="Selected games">
      <p>{selected.length} selected{' '}<span class="muted">Names and covers can be changed later.</span></p>
      <div class="row" use:returnFocus={afterBar}>
        <Button variant="ghost" disabled={importing} onclick={() => { cleared = true; selected = []; }}>Clear</Button>
        <Button variant="primary" disabled={scanning || !catalog} busy={importing} onclick={importGames}>
          {importing ? 'Adding games…' : 'Add selected games'}
        </Button>
      </div>
    </div>
  {/if}
</div>

<style>
  .page {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-4);
    min-width: 0;
  }
  /* Wrap the three actions before a long title breaks in the middle of a word. */
  @media (min-width: 601px) {
    .page > :global(.page-header) {
      grid-template-columns: minmax(min(40%, 16rem), 1fr) minmax(0, auto);
    }
  }
  .back {
    display: inline-flex;
    align-items: center;
    justify-self: start;
    gap: var(--space-1);
    min-height: var(--control-height);
    margin-block: calc(-1 * var(--space-3)) calc(-1 * var(--space-4));
    border-radius: var(--radius-sm);
    color: var(--ink-2);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
    text-decoration: none;
  }
  .back:hover {
    color: var(--ink);
  }
  .back-icon {
    display: inline-flex;
    /* The chevron's own stroke, not its box, starts at the page's edge. */
    margin-inline-start: calc(-1 * var(--space-1));
    transform: rotate(180deg);
  }
  .toolbar {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2) var(--space-3);
  }
  .search {
    flex: 1 1 240px;
    min-width: 0;
  }
  .toolbar .select {
    flex: 0 1 15rem;
  }
  .scanning {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding-block: var(--space-5);
    font-size: var(--text-sm);
  }
  .spinner {
    width: 18px;
    height: 18px;
    border: 2px solid var(--line-strong);
    border-top-color: var(--ink);
    border-radius: 50%;
    animation: spin var(--spin-duration) linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
  .result {
    align-items: center;
    justify-content: space-between;
  }
  .error {
    color: var(--danger);
    overflow-wrap: anywhere;
  }
  .summary {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0 var(--space-4);
  }
  .select-all {
    display: flex;
    align-items: center;
    gap: var(--space-3);
    min-height: var(--control-height);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
    cursor: pointer;
  }
  .known {
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--ink-2);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }
  .known:hover {
    color: var(--ink);
  }
  /* The covers, as on the Games page: the whole tile picks the game. */
  .games {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(100%, 148px), 1fr));
    gap: var(--space-5) var(--space-4);
    margin: 0;
    padding: 0;
    list-style: none;
  }
  .games li {
    min-width: 0;
    scroll-margin-block: var(--space-6) calc(var(--control-height) + var(--space-8));
  }
  .game {
    position: relative;
    display: grid;
    gap: calc(var(--space-2) + 2px);
    cursor: pointer;
  }
  .art {
    border-radius: var(--radius);
  }
  .picked .art {
    box-shadow: var(--ring-selected);
  }
  .off {
    cursor: default;
  }
  .off .art {
    opacity: 0.45;
  }
  .title {
    display: grid;
    justify-items: start;
    gap: 2px;
    min-width: 0;
  }
  .name {
    font-weight: var(--weight-semibold);
    line-height: var(--leading-snug);
    overflow-wrap: anywhere;
  }
  .note {
    color: var(--muted);
    font-size: var(--text-xs);
  }
  .why {
    color: var(--warn);
  }
  .tick {
    position: absolute;
    top: var(--space-3);
    inset-inline-end: var(--space-3);
    width: 24px;
    height: 24px;
  }
  .sources {
    margin: 0;
    padding: 0 var(--inset) var(--space-3);
    list-style: none;
    font-size: var(--text-sm);
  }
  .sources li {
    display: flex;
    flex-wrap: wrap;
    justify-content: space-between;
    gap: 0 var(--space-4);
    padding-block: var(--space-2);
    color: var(--muted);
  }
  .sources strong {
    color: var(--ink);
    font-weight: var(--weight-medium);
  }
  .sources .error {
    flex-basis: 100%;
  }
  .warn {
    color: var(--warn);
  }
  /* Further from the covers than their rows are from each other. */
  .reported {
    margin-block-start: var(--space-5);
  }
  .source-help {
    max-width: 70ch;
    text-wrap: pretty;
    font-size: var(--text-sm);
  }
  .import-bar {
    position: sticky;
    bottom: calc(var(--dock-space, 0px) + var(--space-3));
    z-index: var(--z-sticky);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2) var(--space-5);
    padding: var(--space-3) var(--space-3) var(--space-3) var(--inset);
    border-radius: var(--radius-lg);
    background: var(--panel-raised);
    box-shadow: var(--edge), var(--shadow-pop);
  }
  .import-bar p {
    font-weight: var(--weight-semibold);
  }
  .import-bar .muted {
    margin-inline-start: var(--space-2);
    font-size: var(--text-sm);
    font-weight: var(--weight-regular);
  }
  @media (max-width: 600px) {
    .games {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: var(--space-5) var(--space-3);
    }
    .toolbar .select {
      flex: 1 1 100%;
    }
    .import-bar .muted {
      display: none;
    }
  }
</style>
