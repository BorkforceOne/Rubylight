<script lang="ts">
  import { onMount } from 'svelte';
  import Badge from '../components/Badge.svelte';
  import Button from '../components/Button.svelte';
  import EmptyState from '../components/EmptyState.svelte';
  import SearchField from '../components/SearchField.svelte';
  import GameLabel from '../components/library/GameLabel.svelte';
  import LiveCommandStage from '../components/overview/LiveCommandStage.svelte';
  import { heroGame } from '../components/overview/now-playing';
  import SuspendedGameBanner from '../components/session/SuspendedGameBanner.svelte';
  import LoadState from '../components/LoadState.svelte';
  import PageHeader from '../components/PageHeader.svelte';
  import { errorMessage as reason } from '../lib/errors';
  import Panel from '../components/Panel.svelte';
  import Table from '../components/Table.svelte';
  import { api, CODEC_NAMES, type App, type PrivacyCurtainStatus, type QuickSuspendStatus, type SessionHistoryEntry, type SessionStatus, type StreamSession } from '../lib/api';
  import { confirm, failed } from '../lib/feedback.svelte';
  import { ago, duration, marked, poll, when } from '../lib/format';
  import { isSuspended } from '../lib/quick-suspend';
  import { link } from '../lib/router.svelte';
  import { fetchSessionStatus } from '../lib/session.svelte';
  import {
    aStreamEnded,
    bitrateText,
    categoryLabel,
    durationText,
    formatText,
    fpsText,
    lossText,
    matches,
    p95Text,
    pictureText,
    rateText,
    reasonLabel,
    reasonTone,
  } from '../lib/session-history';

  let streams = $state<StreamSession[] | null>(null);
  let streamsError = $state('');
  let status = $state<SessionStatus | null>(null);
  let quick = $state<QuickSuspendStatus | null>(null);
  let curtain = $state<PrivacyCurtainStatus | null>(null);
  let apps = $state<App[] | null>(null);
  let history = $state<SessionHistoryEntry[] | null>(null);
  let historyError = $state('');
  // The host's caps, so the page names them rather than repeating them.
  let caps = $state<{ limit: number; days: number } | null>(null);
  let query = $state('');

  const shown = $derived(history ? history.filter((entry) => matches(entry, query)) : []);
  /** How many rows the list draws; the host keeps up to 200. */
  let rows = $state(25);
  /** The streams to devices: they get the live command stage, as on Home. */
  const staged = $derived((streams ?? []).filter((stream) => stream.role === 'stream'));
  const others = $derived((streams ?? []).filter((stream) => stream.role !== 'stream'));
  const game = $derived.by(() => {
    const current = heroGame(apps, status);
    return current?.state === 'last' ? null : current;
  });
  /** uuid of the device being disconnected. */
  let disconnecting = $state<string | null>(null);

  async function disconnect(target: StreamSession) {
    const name = target.device_name || 'this device';
    const ok = await confirm({
      title: `Leave on ${name}?`,
      message: 'Every connection from this device ends. The running app stays open, and the device can connect again.',
      confirm: 'Leave',
    });
    if (!ok) return;
    disconnecting = target.uuid;
    try {
      await api.clients.disconnect(target.uuid);
      await refreshStreams();
    } catch (failure) {
      failed(`Could not leave on ${name}.`, failure);
    } finally {
      disconnecting = null;
    }
  }


  let alive = true;
  let latestHistory = 0;

  async function loadHistory() {
    const id = ++latestHistory;
    try {
      const reply = await api.sessions.history();
      if (!alive || id !== latestHistory) return;
      history = reply.sessions;
      caps = { limit: reply.limit, days: reply.days };
      historyError = '';
    } catch (failure) {
      if (!alive || id !== latestHistory) return;
      historyError = reason(failure);
    }
  }

  /** Why the games list could not be read; without it the live game's name silently went missing. */
  let gamesError = $state('');
  let latestGames = 0;
  async function loadGames() {
    const id = ++latestGames;
    try {
      const next = (await api.apps.list()).apps;
      if (!alive || id !== latestGames) return;
      apps = next;
      gamesError = '';
    } catch (failure) {
      if (!alive || id !== latestGames) return;
      apps = null;
      gamesError = reason(failure);
    }
  }

  // Only the newest poll may land, as Home's stream poll does.
  let latest = 0;
  async function refreshStreams() {
    const id = ++latest;
    const [reply, current, paused, curtainReply] = await Promise.allSettled([
      api.sessions.streams(),
      fetchSessionStatus(),
      api.sessions.suspendStatus(),
      api.privacyCurtain.status(),
    ]);
    if (id !== latest) return;
    if (current.status === 'fulfilled') status = current.value;
    quick = paused.status === 'fulfilled' ? paused.value : null;
    curtain = curtainReply.status === 'fulfilled' ? curtainReply.value : null;
    if (reply.status === 'fulfilled') {
      const next = reply.value.sessions ?? [];
      const ended = aStreamEnded(streams, next);
      streams = next;
      streamsError = '';
      // A stream that just left is in the history by now; the slower history
      // poll covers a write that lands after this one.
      if (ended) void marked(loadHistory);
    } else {
      streamsError = reason(reply.reason);
    }
  }

  onMount(() => {
    void loadGames();
    // The first history load is the poll's own; a stream that ends is reloaded
    // at once above, and this slower tick catches anything else.
    const stopHistory = poll(loadHistory, 15_000);
    const stopStreams = poll(refreshStreams, 2000);
    return () => {
      alive = false;
      stopHistory();
      stopStreams();
    };
  });
</script>

<div class="page">
  <PageHeader
    title="Sessions"
    subtitle={caps
      ? `Every stream from this PC, up to the last ${caps.limit}, kept for ${caps.days} days.`
      : 'Every stream from this PC, and how it went.'}
  />

  {#if gamesError}<p class="notice warn" role="status">Couldn't refresh the games list ({gamesError}); the live game's name may be out of date.</p>{/if}
  {#if staged.length}
    <LiveCommandStage label="Live now"
      streams={staged}
      {game}
      {status}
      {quick}
      {curtain}
      stale={Boolean(streamsError)}
      {disconnecting}
      ondisconnect={disconnect}
      onchange={refreshStreams}
    />
  {/if}
  {#if quick && isSuspended(quick)}<SuspendedGameBanner {quick} onchange={refreshStreams} />{/if}
  {#if streamsError || others.length}
  <Panel title={staged.length ? 'Other connections' : 'Live now'} flush>
    {#if streamsError}
      <div class="pad"><LoadState error={streamsError} what="the live streams" stale={streams !== null} onretry={refreshStreams} /></div>
    {/if}
    {#if others.length}
      <ul class="live">
        {#each others as stream, index (index)}
          <li>
            <div class="who">
              <span class="name">{stream.device_name || 'Unnamed device'}</span>
              {#if stream.state === 'STOPPING'}
                <Badge tone="warn">Stopping</Badge>
              {:else}
                <Badge tone="live">Live</Badge>
              {/if}
              {#if stream.guest != null}<Badge>Guest</Badge>{/if}
            </div>
            <span class="numbers">
              {CODEC_NAMES[stream.video_format] ?? 'Unknown video format'}
              {#if stream.width && stream.height}<span class="num">{stream.width} × {stream.height}</span>{/if}
              <span class="num">{fpsText(stream.performance?.fps ?? 0)}</span>
              <span class="num">{(stream.encoder_bitrate_kbps / 1000).toFixed(1)} Mbps</span>
              <span>for <span class="num">{duration(stream.uptime_seconds)}</span></span>
            </span>
          </li>
        {/each}
      </ul>
    {/if}
  </Panel>
  {/if}

  <!-- Nothing to search once the history is known to be empty. -->
  {#snippet search()}
    <div class="search"><SearchField label="Search sessions" placeholder="Search a device or game" bind:value={query} /></div>
  {/snippet}
  <Panel
    title="History"
    description={history?.length ? (query ? `Showing ${shown.length} of ${history.length}` : `${history.length} ${history.length === 1 ? 'session' : 'sessions'}, newest first`) : undefined}
    actions={history === null || history.length > 0 ? search : undefined}
    flush
  >
    {#if history === null}
      <div class="pad"><LoadState error={historyError} what="the session history" onretry={loadHistory} /></div>
    {:else if historyError}
      <div class="pad"><LoadState error={historyError} what="the session history" stale onretry={loadHistory} /></div>
    {:else if history.length === 0}
      <EmptyState icon="logs" title="No sessions yet">
        <p>Streams appear here once they end, with how they ran and why they stopped.</p>
      </EmptyState>
    {:else if shown.length === 0}
      <EmptyState icon="search" title="No matching sessions">
        <p>Nothing in the history matches “{query}”.</p>
      </EmptyState>
    {:else}
      <Table caption="Ended stream sessions" stack>
        <thead>
          <tr>
            <th>Session</th>
            <th>Ended</th>
            <th>Length</th>
            <th>Picture</th>
            <th>Frame rate</th>
            <th>Bitrate</th>
            <th>How it ended</th>
          </tr>
        </thead>
        <tbody>
          {#each shown.slice(0, rows) as entry (entry.id)}
            {@const tone = reasonTone(entry.end_reason)}
            <tr>
              <td class="session"><GameLabel name={entry.app || 'No game'} {apps}>{entry.device_name || 'Unknown device'}</GameLabel></td>
              <td class="num" data-label="Ended"><span class="ago">{ago(entry.ended_unix_ms / 1000)}</span><span class="sub">{when(entry.ended_unix_ms / 1000)}</span></td>
              <td class="num" data-label="Length">{durationText(entry)}</td>
              <td class="num" data-label="Picture">{pictureText(entry)}<span class="sub">{formatText(entry)}</span></td>
              <td class="num" data-label="Frame rate">
                {rateText(entry)}{#if p95Text(entry.p95_fps) !== '–'}<span class="sub">5% low {p95Text(entry.p95_fps)}</span>{/if}
              </td>
              <td class="num" data-label="Bitrate">
                {bitrateText(entry)}{#if lossText(entry) !== '–'}<span class="sub">{lossText(entry)} lost</span>{/if}
              </td>
              <td class="ended" data-label="How it ended">
                <span class={tone}>{reasonLabel(entry.end_reason)}</span>
                {#if categoryLabel(entry.end_category)}<span class="sub">{categoryLabel(entry.end_category)}</span>{/if}
                <div class="next">
                  {#if entry.end_detail}
                    <details>
                      <summary>Why</summary>
                      <p>{entry.end_detail}</p>
                    </details>
                  {/if}
                  {#if tone === 'danger'}<a class="help" href="/help" use:link>Get help<span class="visually-hidden"> with {entry.app || 'this session'}</span></a>{/if}
                </div>
              </td>
            </tr>
          {/each}
        </tbody>
      </Table>
      {#if shown.length > rows}
        <div class="more"><Button onclick={() => (rows += 50)}>Show older sessions</Button></div>
      {/if}
      <p class="footnote">
        Bitrate is what the stream sent on average, and what it asked for when it ended below that.
        5% low is the frame rate the slowest 5% of sampled seconds ran at or below. Lost is the share of
        the video the device reported missing.
      </p>
    {/if}
  </Panel>
</div>

<style>
  /* On its own in a cell, "yesterday" starts with a capital. */
  .ago {
    display: inline-block;
  }
  .ago::first-letter {
    text-transform: uppercase;
  }
  .page {
    display: grid;
    gap: var(--space-5);
    min-width: 0;
  }
  .pad {
    padding: var(--space-4) var(--inset);
  }
  .live {
    list-style: none;
    margin: 0;
    padding: 0;
  }
  .live li {
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-wrap: wrap;
    gap: var(--space-2) var(--space-4);
    padding: var(--space-3) var(--inset);
    border-bottom: 1px solid var(--line);
  }
  .live li:last-child {
    border-bottom: 0;
  }
  .who {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-2);
    min-width: 0;
  }
  .name {
    font-weight: var(--weight-medium);
    overflow-wrap: anywhere;
  }
  .numbers {
    display: flex;
    flex-wrap: wrap;
    gap: 2px var(--space-4);
    color: var(--ink-2);
    font-size: var(--text-sm);
  }
  .search {
    width: 300px;
  }
  @media (max-width: 620px) {
    .search {
      width: calc(100vw - 2 * var(--space-4));
    }
  }
  .session {
    min-width: 180px;
  }
  .next {
    display: flex;
    flex-wrap: wrap;
    align-items: baseline;
    gap: 0 var(--space-3);
  }
  .next > details[open] { flex: 1 0 100%; }
  .help {
    display: inline-flex;
    align-items: center;
    min-width: var(--control-height);
    min-height: var(--control-height);
    font-size: var(--text-xs);
    font-weight: var(--weight-medium);
  }
  td.num {
    white-space: nowrap;
  }
  .ended {
    min-width: 128px;
  }
  .warn {
    color: var(--warn);
  }
  .danger {
    color: var(--danger);
  }
  summary {
    width: fit-content;
    color: var(--muted);
    font-size: var(--text-xs);
  }
  details p {
    max-width: 44ch;
    color: var(--ink-2);
    font-size: var(--text-xs);
    line-height: var(--leading-snug);
  }
  details p::first-letter {
    text-transform: uppercase;
  }
  /* In a stacked row an open reason takes the whole line. */
  @container (max-width: 980px) {
    .ended:has(details[open]) {
      grid-column: 1 / -1;
    }
  }
  .more {
    display: flex;
    justify-content: center;
    padding: var(--space-4) var(--inset);
    border-top: 1px solid var(--line);
  }
  .footnote {
    padding: var(--space-3) var(--inset);
    border-top: 1px solid var(--line);
    color: var(--muted);
    font-size: var(--text-xs);
  }
</style>
