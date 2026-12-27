<script lang="ts">
  /** How the connection does and what this browser may do, for whoever looks for a cause. */
  import WorkButton from './WorkButton.svelte';
  import WorkPanel from './WorkPanel.svelte';
  import { percent } from '../lib/i18n';
  import { statText, type StreamStats } from '../lib/webrtc/stats';
  import type { WorkDiagnosticItem } from '../lib/webrtc/work';

  let {
    items,
    stats = null,
    onclose,
    onreauthorize,
    onretrystream,
    onfallbackhevc,
    canFallbackHevc = false,
    onresetdisplay,
    canResetDisplay = true,
  }: {
    items: WorkDiagnosticItem[];
    stats?: StreamStats | null;
    onclose: () => void;
    onreauthorize?: () => void;
    onretrystream?: () => void;
    onfallbackhevc?: () => void;
    canFallbackHevc?: boolean;
    onresetdisplay?: () => void;
    canResetDisplay?: boolean;
  } = $props();

  const showFallbackHevc = $derived(Boolean(onfallbackhevc && canFallbackHevc));
  const showResetDisplay = $derived(Boolean(onresetdisplay && canResetDisplay));
  const hasRecovery = $derived(Boolean(onretrystream || showFallbackHevc || showResetDisplay));

  /** What is only a fact has no state beside it. */
  const LABELS: Readonly<Record<WorkDiagnosticItem['state'], string>> = { ok: 'OK', warn: 'Limited', blocked: 'Blocked', info: '' };

  /** The figures, each with its one name and nothing where the browser counts nothing. */
  const figures = $derived(
    stats
      ? [
          ['Picture', stats.width && stats.height ? `${stats.width} × ${stats.height}` : '–', stats.codec],
          ['Frame rate', `${statText(stats.fps, 0)} fps`, stats.framesDropped ? `${stats.framesDropped} dropped` : ''],
          ['Bitrate', `${statText(stats.mbps, 1)} Mbps`, ''],
          ['Round trip', `${statText(stats.rttMs, 0)} ms`, stats.jitterMs === null ? '' : `${statText(stats.jitterMs, 1)} ms jitter`],
          ['Packet loss', stats.lossPercent === null ? '–' : percent(statText(stats.lossPercent, 1)), ''],
          ['Decoding', stats.decodeMs === null ? '–' : `${statText(stats.decodeMs, 1)} ms`, ''],
          // Few browsers count these two, so they show only where one does.
          ...(stats.chroma ? [['Chroma', stats.chroma, '']] : []),
          ...(stats.refreshHz === null ? [] : [['Screen', `${statText(stats.refreshHz, 0)} Hz`, '']]),
        ]
      : [],
  );
</script>

{#snippet recover()}
  {#if onretrystream}<WorkButton onclick={onretrystream}>Refresh picture</WorkButton>{/if}
  {#if showFallbackHevc && onfallbackhevc}<WorkButton onclick={onfallbackhevc}>Use HEVC</WorkButton>{/if}
  {#if showResetDisplay && onresetdisplay}<WorkButton onclick={onresetdisplay}>Reset display</WorkButton>{/if}
  {#if onreauthorize}<WorkButton onclick={onreauthorize}>Use a new code</WorkButton>{/if}
{/snippet}

<WorkPanel title="Diagnostics" closeLabel="Close diagnostics" {onclose} foot={hasRecovery || onreauthorize ? recover : undefined}>
  {#if figures.length > 0}
    <dl aria-label="Connection figures">
      {#each figures as [label, value, more] (label)}
        <div>
          <dt>{label}</dt>
          <dd class="num">{value}{#if more}{' '}<span class="fact">· {more}</span>{/if}</dd>
        </div>
      {/each}
    </dl>
  {/if}

  <ul class="rows">
    {#each items as item (item.id)}
      <li>
        <div class="what">
          <span class="name">{item.label}</span>
          <span class="fact">{item.detail}</span>
          {#if item.recovery}<span class="next">{item.recovery}</span>{/if}
        </div>
        {#if LABELS[item.state]}<span class="state {item.state}">{LABELS[item.state]}</span>{/if}
      </li>
    {/each}
  </ul>
</WorkPanel>

<style>
  dl {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(min(9rem, 100%), 1fr));
    gap: var(--space-4);
    margin: 0;
  }
  dt {
    color: var(--muted);
    font-size: var(--text-xs);
  }
  dd {
    margin: 0;
    font-weight: var(--weight-semibold);
  }
  dd .fact {
    font-weight: var(--weight-regular);
  }
  .next {
    font-size: var(--text-xs);
    line-height: var(--leading-snug);
  }
  .state {
    align-self: flex-start;
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    line-height: calc(var(--text-sm) * var(--leading-snug));
  }
  .state::before {
    content: '';
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: currentColor;
  }
  .ok {
    color: var(--ink-2);
  }
  .ok::before {
    background: var(--ok);
  }
  .warn {
    color: var(--warn);
  }
  .blocked {
    color: var(--danger);
  }
</style>
