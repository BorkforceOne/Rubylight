<script lang="ts">
  import { SvelteSet } from 'svelte/reactivity';
  import Button from '../Button.svelte';
  import LoadState from '../LoadState.svelte';
  import Panel from '../Panel.svelte';
  import { api, type ApiToken } from '../../lib/api';
  import { confirm, failed } from '../../lib/feedback.svelte';
  import { when } from '../../lib/format';
  import { permissions } from './scopes';

  let {
    tokens,
    error,
    onchange,
  }: { tokens: ApiToken[] | null; error: string; onchange: () => Promise<void> } = $props();

  const SUMMARY = 3;
  const expanded = new SvelteSet<string>();
  let revoking = $state<string | null>(null);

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

<Panel title="Tokens" description={tokens?.length ? `${tokens.length} ${tokens.length === 1 ? 'token' : 'tokens'}` : undefined} flush>
  {#if tokens && error}
    <!-- A failed refresh (after a revoke, say) must not pass the old list off as current. -->
    <div class="pad"><LoadState {error} what="the tokens" stale onretry={onchange} /></div>
  {/if}
  {#if tokens === null}
    <div class="pad"><LoadState {error} what="the tokens" onretry={onchange} /></div>
  {:else}
    <ul>
      {#each tokens as token (token.hash)}
        {@const list = permissions(token.scopes)}
        {@const open = expanded.has(token.hash)}
        <li>
          <div class="info">
            <strong>Created {created(token.created_at)}</strong>
            <p class="scopes mono">
              {open ? list.join(', ') : list.slice(0, SUMMARY).join(', ')}{#if !open && list.length > SUMMARY}, …{/if}
            </p>
            {#if list.length > SUMMARY}
              <button
                class="more"
                aria-expanded={open}
                onclick={() => (open ? expanded.delete(token.hash) : expanded.add(token.hash))}
              >
                {open ? 'Show fewer' : `Show all ${list.length}`}
              </button>
            {/if}
          </div>
          <Button
            size="sm"
            variant="danger"
            busy={revoking === token.hash}
            disabled={revoking !== null}
            onclick={() => revoke(token)}
          >
            Revoke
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
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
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
    flex: 1 1 260px;
    justify-items: start;
    gap: 2px;
    min-width: 0;
  }
  .scopes {
    color: var(--muted);
    font-size: var(--text-xs);
    line-height: var(--leading);
    overflow-wrap: anywhere;
  }
  .more {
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
