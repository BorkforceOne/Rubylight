<script lang="ts">
  import { link } from '../../lib/router.svelte';
  import { settingLink } from '../../lib/quick-switch';
  import Button from '../Button.svelte';
  import Icon from '../Icon.svelte';
  import StatusPill from '../StatusPill.svelte';
  import WorkDesktops from './WorkDesktops.svelte';
  import {
    checkStateLabel,
    checkStatePill,
    summarizeChecks,
    type WorkstationCheck,
    type WorkstationRepairAction,
  } from '../../lib/workstations';

  let {
    checks,
    enabled = false,
    stale = false,
    repair = null,
    repairing = false,
    disabled = false,
    onrepair,
  }: {
    checks: WorkstationCheck[];
    enabled?: boolean;
    stale?: boolean;
    repair?: WorkstationRepairAction | null;
    repairing?: boolean;
    disabled?: boolean;
    onrepair?: (action: WorkstationRepairAction) => void;
  } = $props();

  // Keep the host's explanation intact. Platform and sign-in restrictions
  // come first, then a failed encoder with a direct route to its settings.
  const blocked = $derived(checks.filter((check) => check.state === 'blocked'));
  const ordered = $derived([
    ...blocked,
    ...checks.filter((check) => check.state === 'unknown'),
    ...checks.filter((check) => check.state === 'pending'),
    ...checks.filter((check) => check.state === 'pass'),
  ]);
  const first = $derived(stale ? undefined :
    blocked.find((check) => check.id === 'windows' || check.id === 'console') ??
    blocked.find((check) => check.id === 'encoder') ??
    ordered.find((check) => check.state !== 'pass'));
  const remaining = $derived(ordered.filter((check) => check !== first));
  const summary = $derived(summarizeChecks(remaining));
  const counts = $derived([
    summary.blocked && `${summary.blocked} blocked`,
    summary.unknown && `${summary.unknown} unknown`,
    summary.pending && `${summary.pending} pending`,
    summary.pass && `${summary.pass} passed`,
  ].filter(Boolean).join(' · '));
</script>

{#snippet finding(check: WorkstationCheck)}
  <div class="check">
    <h3>{check.title}</h3>
    <StatusPill status={checkStatePill(check.state)} label={checkStateLabel(check.state)} />
  </div>
  {#if check.detail}<p>{check.detail}</p>{/if}
  {#if check.id === 'encoder' && check.state === 'blocked' && !stale}
    <a href={settingLink('encoder')} use:link>Encoder settings <Icon name="chevron" size={14} /></a>
  {/if}
  {#if check.repair && !stale && onrepair}
    <div class="repair-inline">
      <Button size="sm" variant="secondary" icon="maintenance" disabled={disabled || repairing} busy={repairing} onclick={() => check.repair && onrepair(check.repair)}>
        {check.repair.label}
      </Button>
      {#if check.repair.summary}<span class="repair-note">{check.repair.summary}</span>{/if}
    </div>
  {/if}
{/snippet}

<section class="readiness" aria-labelledby="work-availability">
  <div class="lead">
    <div class="art"><WorkDesktops /></div>
    <div class="copy">
      <h2 id="work-availability" aria-live="polite">
        {#if stale}
          Work status is out of date
        {:else if !enabled}
          Work streaming is unavailable
        {:else if first || !checks.length}
          Review this PC’s checks
        {:else}
          Review Work access
        {/if}
      </h2>
      <p>
        {#if stale}
          Check again to confirm this PC’s status and saved permissions.
        {:else if !enabled}
          This build can’t stream a separate Windows desktop. Keep your Windows and firewall settings as they are.
        {:else if !checks.length}
          Rubylight reported no PC checks. Refresh after startup to check again.
        {:else if first}
          Rubylight hasn’t verified all the checks for a separate Windows desktop.
        {:else}
          Work uses a separate Windows desktop. Choose which paired devices may view or control it.
        {/if}
      </p>
      {#if first}
        <div class="finding">{@render finding(first)}</div>
      {/if}
      {#if repair && !stale && onrepair}
        <div class="repair-box">
          <div class="repair-text">
            <strong>{repair.label}</strong>
            {#if repair.summary}<p>{repair.summary}</p>{/if}
            {#if repair.requires_elevation || repair.requires_restart}
              <p class="repair-meta">
                {[
                  repair.requires_elevation ? 'Requires administrator confirmation' : '',
                  repair.requires_restart ? 'Requires a Windows restart after applying' : '',
                ].filter(Boolean).join(' · ')}
              </p>
            {/if}
          </div>
          <Button size="sm" variant="primary" icon="maintenance" disabled={disabled || repairing} busy={repairing} onclick={() => onrepair(repair)}>
            Review repair
          </Button>
        </div>
      {/if}
      <a class="home" href="/" use:link><Icon name="gamepad" size={20} />Game streaming on Home<Icon name="chevron" size={14} /></a>
    </div>
  </div>

  {#if remaining.length}
    <details class="checks">
      <summary>
        <span class="label">{stale ? 'Last known PC checks' : first ? 'Other PC checks' : 'PC checks'}</span>
        <span class="counts">{counts}</span>
      </summary>
      <ul>
        {#each remaining as check}
          <li>{@render finding(check)}</li>
        {/each}
      </ul>
    </details>
  {/if}
</section>

<style>
  .readiness {
    container-type: inline-size;
    min-width: 0;
    padding: var(--inset) var(--inset) 0;
    border: 1px solid var(--line);
    border-radius: var(--radius-lg);
    background: var(--panel);
  }
  .lead {
    display: grid;
    grid-template-columns: minmax(0, 1fr) min(26%, 226px);
    align-items: center;
    gap: var(--space-6);
    padding-block-end: var(--space-4);
  }
  .art { grid-column: 2; grid-row: 1; }
  .copy { grid-column: 1; grid-row: 1; }
  h2 { font-size: clamp(var(--text-lg), 3.2cqw, var(--text-xl)); text-wrap: balance; }
  .copy > p {
    margin-top: var(--space-2);
    max-width: 68ch;
  }
  .finding {
    display: grid;
    justify-items: start;
    gap: var(--space-1);
    margin-top: var(--space-4);
  }
  p { color: var(--ink-2); line-height: var(--leading); max-width: 75ch; }
  a {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    min-height: var(--control-height);
    color: var(--accent-text);
    font-weight: var(--weight-semibold);
    text-decoration: none;
    border-radius: var(--radius-sm);
  }
  .home { margin-top: var(--space-1); }
  a:hover { text-decoration: underline; }
  .checks { border-top: 1px solid var(--line); }
  summary {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    gap: var(--space-1) var(--space-3);
    padding-block: var(--space-4);
  }
  .label { font-weight: var(--weight-semibold); font-size: var(--text); }
  .counts { color: var(--muted); justify-self: end; font-variant-numeric: tabular-nums; }
  summary::after { grid-column: 2; grid-row: 1; margin-inline-end: var(--space-2); }
  summary:hover .label { color: var(--accent-text); }
  ul { list-style: none; margin: 0; padding: 0; }
  li {
    display: grid;
    grid-template-columns: minmax(14rem, 35%) minmax(0, 1fr);
    gap: var(--space-1) var(--space-5);
    padding: var(--space-3) 0;
    border-top: 1px solid var(--line);
  }
  .check { display: flex; flex-wrap: wrap; align-items: center; align-content: start; gap: var(--space-2); }
  h3 { font-family: var(--font); font-size: var(--text-sm); font-weight: var(--weight-semibold); }
  li a { grid-column: 2; justify-self: start; }
  .repair-inline {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    margin-top: var(--space-1);
  }
  .repair-note,
  .repair-meta {
    font-size: var(--text-xs);
    color: var(--muted);
  }
  .repair-box {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    margin-top: var(--space-4);
    padding: var(--space-3) var(--space-4);
    border: 1px solid var(--warn-line);
    border-radius: var(--radius);
    background: var(--warn-soft);
  }
  .repair-text {
    display: grid;
    gap: var(--space-1);
    min-width: 0;
  }
  .repair-text strong {
    font-size: var(--text-sm);
    color: var(--ink);
  }
  @container (min-width: 561px) {
    summary { grid-template-columns: minmax(0, 1fr) auto auto; }
    summary::after { grid-column: 3; }
  }
  @container (max-width: 560px) {
    .lead { grid-template-columns: minmax(0, 1fr) auto; gap: var(--space-2); padding-block: 0 var(--space-2); }
    .art { width: clamp(70px, 22cqw, 104px); }
    .copy { display: contents; }
    .copy > p, .finding, .home, .repair-box { grid-column: 1 / -1; margin-top: 0; }
    .copy > p { font-size: var(--text-sm); }
    .finding { margin-block-start: var(--space-1); }
    .home { justify-self: start; }
    .counts { grid-column: 1; justify-self: start; font-size: var(--text-xs); }
    summary::after { grid-row: 1 / span 2; }
    li { grid-template-columns: minmax(0, 1fr); gap: var(--space-2); }
    li a { grid-column: 1; }
  }
</style>
