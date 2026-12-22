<script lang="ts" module>
  export interface WorkAgentAction {
    timestamp_ms: number;
    tool: string;
    summary: string;
    outcome: string;
  }

  export interface WorkAgentState {
    active: boolean;
    paused: boolean;
    awaiting_approval?: boolean;
    pending_request_id?: string | null;
    killed?: boolean;
    cooldown_remaining_ms?: number;
    hotkey: string;
    recent_actions: WorkAgentAction[];
  }
</script>

<script lang="ts">
  import { untrack } from 'svelte';

  /**
   * An AI agent works on this desktop: a border around the picture and one line at the top, with
   * what stops it. Both stay whatever the bar does, so whoever watches always sees it and can take
   * over with one press. It never moves: the bar comes and goes under it, so a press on its way to
   * Take over always lands there.
   *
   * It imports nothing but Svelte: Web80Features.test.mjs compiles it alone to check that Approve
   * stays bound to the request it was drawn for.
   */
  let {
    agent = null,
    busy = false,
    takeoverBusy = undefined,
    height = $bindable(0),
    onpause,
    ontakeover,
    onapprove,
    ondeny,
    onreset,
  }: {
    agent?: WorkAgentState | null;
    busy?: boolean;
    /** Independent busy state for emergency Take over so non-takeover actions never lock it out. */
    takeoverBusy?: boolean;
    /** What the line at the top takes, for the panels that stand under it. */
    height?: number;
    onpause?: () => void;
    ontakeover?: () => void;
    onapprove?: (requestId: string) => void;
    ondeny?: () => void;
    onreset?: () => void;
  } = $props();

  const takeoverDisabled = $derived(takeoverBusy ?? busy);

  let feedOpen = $state(false);

  const visible = $derived(
    Boolean(agent && (agent.active || agent.paused || agent.awaiting_approval || agent.killed)),
  );
  const isPaused = $derived(
    Boolean(agent?.paused || agent?.awaiting_approval || agent?.killed),
  );
  const pendingRequestId = $derived(
    agent?.awaiting_approval && typeof agent.pending_request_id === 'string'
      ? agent.pending_request_id.trim()
      : '',
  );
  const hotkey = $derived(agent?.hotkey?.trim() || 'Ctrl+Alt+Esc');
  const lastFiveActions = $derived(agent?.recent_actions ? agent.recent_actions.slice(-5) : []);
  const title = $derived(
    agent?.killed
      ? 'The AI agent is stopped'
      : agent?.awaiting_approval
        ? 'An AI agent wants to work here'
        : agent?.paused
          ? 'The AI agent is paused'
          : 'An AI agent is working',
  );
  const fact = $derived(
    agent?.killed
      ? 'It let go of keyboard and mouse.'
      : agent?.awaiting_approval
        ? 'It would use the keyboard and mouse.'
        : `${hotkey} takes over`,
  );

  let hud = $state<HTMLDivElement>();
  $effect(() => {
    const element = hud;
    if (!element || typeof ResizeObserver === 'undefined') {
      height = 0;
      return;
    }
    const watch = new ResizeObserver(() => (height = element.offsetHeight));
    watch.observe(element);
    return () => {
      watch.disconnect();
      height = 0;
    };
  });

  function formatTime(ms: number): string {
    if (!Number.isFinite(ms) || ms <= 0) return '–';
    const d = new Date(ms);
    if (Number.isNaN(d.getTime())) return '–';
    return d.toLocaleTimeString([], { hour: '2-digit', minute: '2-digit', second: '2-digit' });
  }
</script>

{#if visible && agent}
  <div class="agent-perimeter" class:paused={isPaused} aria-hidden="true"></div>

  <div class="agent-hud" class:paused={isPaused} role="status" aria-live="polite" bind:this={hud}>
    <div class="agent-badge">
      <span class="agent-dot" class:still={isPaused} aria-hidden="true"></span>
      <span class="agent-words"><strong>{title}</strong><span>{fact}</span></span>
      <div class="agent-controls">
        {#if agent.awaiting_approval}
          {#if onapprove && pendingRequestId}
            {#key pendingRequestId}
              {@const boundId = untrack(() => pendingRequestId)}
              <button
                type="button"
                class="agent-btn takeover"
                data-request-id={boundId}
                disabled={busy}
                onclick={() => onapprove?.(boundId)}
              >
                Approve
              </button>
            {/key}
          {/if}
          {#if ondeny}
            <button type="button" class="agent-btn" disabled={busy} onclick={ondeny}>
              Deny
            </button>
          {/if}
        {:else if agent.killed}
          {#if onreset}
            <button type="button" class="agent-btn takeover" disabled={busy} onclick={onreset}>
              Reset
            </button>
          {/if}
        {:else}
          {#if agent.active && !agent.paused && onpause}
            <button type="button" class="agent-btn" disabled={busy} onclick={onpause}>
              Pause
            </button>
          {/if}
          {#if ontakeover}
            <button type="button" class="agent-btn takeover" disabled={takeoverDisabled} onclick={ontakeover}>
              Take over
            </button>
          {/if}
        {/if}
        {#if lastFiveActions.length > 0}
          <button
            type="button"
            class="agent-btn feed-toggle"
            aria-expanded={feedOpen}
            aria-controls="work-agent-mini-feed"
            onclick={() => (feedOpen = !feedOpen)}
          >
            {feedOpen ? 'Hide' : `Last ${lastFiveActions.length} steps`}
          </button>
        {/if}
      </div>
    </div>

    {#if feedOpen && lastFiveActions.length > 0}
      <ol id="work-agent-mini-feed" class="agent-feed" aria-label="Recent AI agent actions">
        {#each lastFiveActions as entry, index (`${entry.timestamp_ms}-${index}`)}
          <li class="agent-feed-row">
            <span class="feed-time num">{formatTime(entry.timestamp_ms)}</span>
            <span class="feed-summary">{entry.summary || entry.tool}</span>
            {#if entry.outcome !== 'ok'}<strong class="feed-outcome">{entry.outcome}</strong>{/if}
          </li>
        {/each}
      </ol>
    {/if}
  </div>
{/if}

<style>
  /* Opaque, unblurred and never in the way of the pointer. */
  .agent-perimeter {
    position: fixed;
    inset: 0;
    z-index: var(--z-sticky);
    pointer-events: none;
    border: 2px solid var(--agent-active-border);
    box-shadow: none;
  }
  .agent-perimeter.paused {
    border-color: var(--agent-paused-border);
  }
  .agent-hud {
    --fill: var(--agent-active-fill);
    --rim: var(--agent-active-rim);
    --words: var(--agent-active-ink);
    position: fixed;
    top: max(var(--space-3), env(safe-area-inset-top));
    inset-inline: var(--space-2);
    z-index: var(--z-overlay);
    display: grid;
    justify-items: center;
    gap: var(--space-2);
    pointer-events: none;
  }
  .agent-hud.paused {
    --fill: var(--agent-paused-fill);
    --rim: var(--agent-paused-rim);
    --words: var(--agent-paused-ink);
  }
  .agent-badge,
  .agent-feed {
    box-sizing: border-box;
    max-width: 100%;
    border: 1px solid var(--rim);
    background: var(--fill);
    color: var(--words);
    pointer-events: auto;
  }
  .agent-badge {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2) var(--space-3);
    padding: var(--space-1-5);
    padding-inline-start: var(--space-4);
    border-radius: var(--radius-lg);
  }
  .agent-dot {
    flex: none;
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: var(--rim);
    animation: agent-beat var(--pulse-duration) ease-in-out infinite;
  }
  .agent-dot.still {
    animation: none;
  }
  @keyframes agent-beat {
    50% {
      opacity: 0.35;
    }
  }
  .agent-words {
    display: grid;
    flex: 1 1 auto;
    min-width: 0;
    margin-inline-end: var(--space-3);
    font-size: var(--text-xs);
    line-height: var(--leading-snug);
  }
  .agent-words strong {
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
  }
  .agent-controls {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-1-5);
  }
  .agent-btn {
    min-height: var(--control-height);
    padding: var(--space-1) var(--space-4);
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: color-mix(in srgb, var(--words) 14%, var(--fill));
    color: var(--words);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    cursor: pointer;
  }
  .agent-btn:hover:not(:disabled) {
    background: color-mix(in srgb, var(--words) 24%, var(--fill));
  }
  .agent-btn.takeover {
    background: var(--words);
    color: var(--fill);
  }
  .agent-btn.takeover:hover:not(:disabled) {
    background: color-mix(in srgb, var(--words) 86%, var(--fill));
  }
  .agent-btn:disabled {
    opacity: 0.6;
    cursor: progress;
  }
  .agent-btn:focus-visible {
    outline: var(--focus-width) solid var(--words);
    outline-offset: var(--focus-offset);
  }
  .agent-feed {
    display: grid;
    gap: var(--space-1-5);
    width: min(30rem, 100%);
    margin: 0;
    padding: var(--space-3) var(--space-4);
    border-radius: var(--radius-lg);
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
    list-style: none;
  }
  .agent-feed-row {
    display: grid;
    grid-template-columns: auto minmax(0, 1fr) auto;
    align-items: baseline;
    gap: var(--space-3);
  }
  .feed-time {
    font-size: var(--text-xs);
  }
  .feed-summary {
    overflow-wrap: anywhere;
  }
  @media (max-width: 599px) {
    .agent-badge {
      width: 100%;
    }
    .agent-words {
      flex-basis: 70%;
      margin-inline-end: 0;
      padding-block-start: var(--space-1);
    }
    .agent-controls {
      width: 100%;
    }
    .agent-btn {
      flex: 1 1 auto;
      padding-inline: var(--space-2);
      white-space: nowrap;
    }
  }
</style>
