<script lang="ts">
  import { lower } from '../../lib/i18n';
  import { hostChecks, isProblem, problems, type Check, type Tone } from '../../lib/host-readiness';
  import { dismissWarning, fixes } from '../../lib/host-fixes.svelte';
  import { checkLink } from './game-readiness';
  import ReviewFix from './ReviewFix.svelte';
  import StatusPill, { type Status } from '../StatusPill.svelte';
  import Button from '../Button.svelte';
  import Panel from '../Panel.svelte';
  import type { Metadata, PowerStatus } from '../../lib/api';

  let {
    metadata,
    power = null,
    error,
    checking,
    onrecheck,
    onfixed,
    skip,
    compact = false,
  }: {
    metadata: Metadata | null;
    /** The wake status, for whether devices can wake this PC; null leaves that check out. */
    power?: PowerStatus | null;
    error: string | null;
    checking: boolean;
    onrecheck: () => void;
    /** A fix changed the PC: the new wake status when it was a wake fix. */
    onfixed?: (power: PowerStatus | null) => void;
    /** A problem the page already shows with its fix (Home's top), left out here. */
    skip?: string;
    compact?: boolean;
  } = $props();

  const PILLS: Record<Tone, Status> = { ok: 'ready', neutral: 'idle', warn: 'warning', danger: 'error' };
  const plural = (count: number, one: string, many: string) => `${count} ${count === 1 ? one : many}`;
  // Problems only, each with its fix; what is fine folds into one line below them.
  const found = $derived(metadata ? problems(metadata, power, fixes.dismissed).filter((check) => check.id !== skip) : []);
  const fine = $derived(metadata ? hostChecks(metadata, power).filter((check) => !isProblem(check)) : []);
  const ready = $derived(fine.filter((check) => check.tone === 'ok').length);
  const rest = $derived(fine.filter((check) => check.tone !== 'ok').map((check) => `${check.title} ${lower(check.state)}`));
  const fineLabel = $derived(`${plural(ready, 'check', 'checks')} ready${rest.length ? ` · ${rest.join(', ')}` : ''}`);
  const summary = $derived(
    error || !metadata || found.length ? undefined : metadata.encoder_status.state === 'checking' ? 'Checking this PC…' : 'This PC passed its streaming checks.',
  );
</script>

{#snippet row(check: Check, problem: boolean)}
  <li>
    <div class="body">
      <div class="head">
        <h3>{check.title}</h3>
        <StatusPill status={PILLS[check.tone]} label={check.state} />
      </div>
      <p>{check.text}</p>
      {#if check.help}<p class="help">{check.help}</p>{/if}
      {#if check.detail}
        <!-- The host's own words: open for a problem, a click away otherwise. -->
        <details open={problem}>
          <summary>Details</summary>
          <p class="detail">{check.detail}</p>
        </details>
      {/if}
    </div>
    {#if check.fix || check.warning || check.href}
      <div class="row-actions">
        {#if check.href}<Button size="sm" variant="ghost" href={checkLink(check)}>{check.settings}</Button>{/if}
        {#if check.warning}
          <Button size="sm" variant="ghost" busy={fixes.running === check.id} disabled={Boolean(fixes.running)} onclick={() => dismissWarning(check, onrecheck)}>
            Dismiss<span class="visually-hidden"> {check.title}</span>
          </Button>
        {/if}
        {#if check.fix}
          <ReviewFix {check} {onfixed} {onrecheck} />
        {/if}
      </div>
    {/if}
  </li>
{/snippet}

<!-- Home's checks: only what needs a look, with the way to Help; a ready PC's checks on request. -->
{#if compact && !error && found.length}
  <section aria-label="Streaming checks">
    <Panel title="Needs attention" flush>
      {#snippet actions()}<Button size="sm" variant="ghost" icon="refresh" busy={checking} onclick={onrecheck}>Recheck</Button>{/snippet}
      <ul>{#each found as check (check.id)}{@render row(check, false)}{/each}</ul>
    </Panel>
  </section>
{:else}
  <Panel title={found.length ? 'Needs attention' : 'Checks'} description={summary} flush>
    {#snippet actions()}
      {#if found.length}<Button size="sm" variant="ghost" icon="help" href="/help">Help</Button>{/if}
      <Button size="sm" variant="ghost" icon="refresh" busy={checking} onclick={onrecheck}>Recheck</Button>
    {/snippet}
    {#if error}
      <p class="notice danger error" role="alert">This PC's details didn't load: {error}</p>
    {/if}
    {#if !metadata || error}
      {#if !error}<p class="placeholder muted">Checking this PC…</p>{/if}
    {:else}
      <ul>
        {#each found as check (check.id)}{@render row(check, true)}{/each}
        {#if found.length && fine.length}
          <li class="fine">
            <details>
              <summary><span class="ok-dot" aria-hidden="true"></span>{fineLabel}</summary>
              <ul>{#each fine as check (check.id)}{@render row(check, false)}{/each}</ul>
            </details>
          </li>
        {:else}
          {#each fine as check (check.id)}{@render row(check, false)}{/each}
        {/if}
      </ul>
    {/if}
  </Panel>
{/if}

<style>
  ul {
    container-type: inline-size;
    margin: 0;
    padding: 0;
    list-style: none;
  }
  li {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2) var(--space-5);
    padding: var(--space-4) var(--inset);
  }
  li + li {
    border-top: 1px solid var(--line);
  }
  .body {
    display: grid;
    flex: 1 1 22rem;
    gap: 2px;
    min-width: 0;
    color: var(--muted);
  }
  .head {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-3);
  }
  h3 {
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    letter-spacing: 0;
  }
  .help {
    color: var(--ink-2);
  }
  details {
    font-size: var(--text-xs);
    color: var(--muted);
  }
  summary {
    width: fit-content;
  }
  .detail {
    padding: var(--space-2) var(--space-3);
    border-radius: var(--radius-sm);
    background: var(--sunken);
    color: var(--ink-2);
    line-height: var(--leading-snug);
    overflow-wrap: anywhere;
  }
  .row-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
  }
  /* A quiet button has no edge to see, so its words line up with the row's instead. */
  .row-actions:has(> :global(.ghost:last-child)) {
    margin-inline-end: calc(-1 * (var(--space-3) + 3px));
  }
  @container (max-width: 560px) {
    .row-actions,
    .row-actions:has(> :global(.ghost:last-child)) {
      width: 100%;
      margin-inline-end: 0;
    }
    .row-actions > :global(.ghost:first-child) {
      margin-inline-start: calc(-1 * (var(--space-3) + 3px));
    }
  }
  /* What is fine: one quiet line that opens to the checks. */
  .fine {
    display: block;
    padding-block: var(--space-1);
  }
  .fine > details {
    color: var(--ink-2);
    font-size: var(--text-sm);
  }
  .fine summary {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
  }
  .ok-dot {
    flex: none;
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: var(--ok);
  }
  .fine li {
    padding-inline: 0;
  }
  .fine ul {
    border-top: 1px solid var(--line);
  }
  .placeholder {
    padding: var(--space-4);
  }
  .error {
    margin: var(--space-4);
  }
</style>
