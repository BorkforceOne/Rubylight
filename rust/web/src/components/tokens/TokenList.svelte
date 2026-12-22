<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity';
  import Button from '../Button.svelte';
  import LoadState from '../LoadState.svelte';
  import Panel from '../Panel.svelte';
  import { api, type ApiToken } from '../../lib/api';
  import { confirm, failed } from '../../lib/feedback.svelte';
  import { when } from '../../lib/format';
  import { keepRowFocus } from '../../lib/design/focus';
  import { methodWord, permissions, scopeLabel } from './scopes';

  let {
    tokens,
    error,
    onchange,
  }: { tokens: ApiToken[] | null; error: string; onchange: () => Promise<void> } = $props();

  const SUMMARY = 3;
  const expanded = new SvelteSet<string>();
  let revoking = $state<string | null>(null);

  /** "Games (view, change)": what a path lets a script do, in the words the permissions are picked by. */
  const powers = (token: ApiToken) =>
    token.scopes.map((scope) => `${scopeLabel(scope.path)} (${[...new Set(scope.methods.map(methodWord))].join(', ').toLowerCase()})`);
  const created = (value: number | string) => (typeof value === 'number' ? when(value) : value);

  async function revoke(token: ApiToken) {
    const ok = await confirm({
      title: 'Revoke this token?',
      message: `Scripts using the token created ${created(token.created_at)} lose access immediately. This cannot be undone.`,
      confirm: 'Revoke',
      danger: true,
    });
    if (!ok) return;
    revoking = token.hash;
    try {
      await api.tokens.revoke(token.hash);
      await onchange();
    } catch (failure) {
      failed('Revoking the token failed', failure, 'danger');
    } finally {
      revoking = null;
    }
  }
</script>

<Panel title="Tokens" description={tokens && tokens.length > 1 ? `${tokens.length} tokens` : undefined} flush>
  {#if tokens && error}
    <!-- A failed refresh (after a revoke, say) must not pass the old list off as current. -->
    <div class="pad"><LoadState {error} what="the tokens" stale onretry={onchange} /></div>
  {/if}
  {#if tokens === null}
    <div class="pad"><LoadState {error} what="the tokens" onretry={onchange} /></div>
  {:else}
    <ul {@attach keepRowFocus}>
      {#each tokens as token (token.hash)}
        {@const list = powers(token)}
        {@const open = expanded.has(token.hash)}
        <li>
          <div class="info">
            <strong>Created {created(token.created_at)}</strong>
            <p class="scopes">{(open ? list : list.slice(0, SUMMARY)).join(', ')}{#if !open && list.length > SUMMARY}, …{/if}</p>
            {#if open}<p class="scopes mono">{permissions(token.scopes).join(', ')}</p>{/if}
            <button
              class="more"
              aria-expanded={open}
              onclick={() => (open ? expanded.delete(token.hash) : expanded.add(token.hash))}
            >
              {open ? 'Show fewer' : list.length > SUMMARY ? `Show all ${list.length}` : 'Show paths'}<span class="visually-hidden">{` of the token created ${created(token.created_at)}`}</span>
            </button>
          </div>
          <Button
            size="sm"
            variant="danger"
            busy={revoking === token.hash}
            disabled={revoking !== null}
            onclick={() => revoke(token)}
          >
            Revoke<span class="visually-hidden">{` ${created(token.created_at)}`}</span>
          </Button>
        </li>
      {/each}
    </ul>
    <p class="usage">Scripts send their token with each request: <code>Authorization: Bearer &lt;token&gt;</code></p>
  {/if}
</Panel>

<style>
  .pad {
    padding: var(--space-4) var(--inset);
  }
  ul {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  li {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--space-3) var(--space-4);
    padding: var(--space-3) var(--inset);
    font-size: var(--text-sm);
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  .usage {
    padding: var(--space-3) var(--inset);
    border-top: 1px solid var(--line);
    color: var(--muted);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }
  .info {
    display: grid;
    justify-items: start;
    gap: 2px;
    min-width: 0;
  }
  .scopes {
    color: var(--muted);
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
    overflow-wrap: anywhere;
  }
  .scopes.mono {
    margin-top: var(--space-1);
    font-size: var(--text-xs);
  }
  .more {
    margin-block: calc(-1 * var(--space-2));
    padding: 0;
    border: 0;
    border-radius: var(--radius-sm);
    background: none;
    color: var(--ink-2);
    font-weight: var(--weight-medium);
    text-decoration: underline;
    text-underline-offset: 3px;
    cursor: pointer;
  }
  .more:hover {
    color: var(--ink);
  }
</style>
