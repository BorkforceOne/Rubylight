<script lang="ts">
  /**
   * The live stage's traces: frame rate, bitrate and host frame time, each a figure over its last
   * two minutes. Only mounted while the stream’s details are open.
   */
  import Sparkline from './Sparkline.svelte';
  import { duration } from '../../lib/format';
  import PipelineTimeline from './PipelineTimeline.svelte';
  import type { Trace, Phase } from './studio-telemetry';

  let { traces, phases = [], stale = false }: { traces: Trace[]; phases?: Phase[]; stale?: boolean } = $props();
</script>

<dl class="traces" class:stale>
  {#each traces as trace (trace.id)}
    <div class="trace {trace.id}">
      <dt>{trace.label}</dt>
      <dd class="figure"><strong class="num">{trace.now}</strong> {trace.unit}</dd>
      <dd class="sub">{trace.sub}</dd>
      {#if trace.values.length > 1}
        <dd class="spark">
          <Sparkline fit area values={trace.values} label="{trace.label} over the last {duration(trace.values.length)}" />
        </dd>
      {/if}
    </div>
  {/each}
</dl>
<PipelineTimeline {phases} />

<style>
  .traces {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: var(--space-3);
    margin: 0;
    min-width: 0;
  }
  .trace {
    display: grid;
    align-content: start;
    gap: 2px;
    min-width: 0;
    padding: var(--space-3) var(--space-4);
    border: 1px solid var(--line);
    border-radius: var(--radius);
    background: var(--bg);
  }
  dt {
    color: var(--ink-2);
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    letter-spacing: var(--tracking-label);
    text-transform: uppercase;
  }
  dd {
    margin: 0;
  }
  .figure {
    color: var(--ink-2);
    font-size: var(--text-sm);
  }
  .figure strong {
    color: var(--ink);
    font-family: var(--mono);
    font-size: var(--text-lg);
    font-weight: var(--weight-semibold);
    letter-spacing: var(--tracking-tight);
    line-height: var(--leading-tight);
  }
  .sub {
    color: var(--ink-2);
    font-size: var(--text-xs);
  }
  /* Each trace in its own colour; the baseline stays quiet. */
  .spark {
    margin-top: var(--space-2);
  }
  .network .spark,
  .fps .spark {
    --ink-2: var(--ok);
  }
  .bitrate .spark {
    --ink-2: var(--focus);
  }
  .host .spark {
    --ink-2: var(--accent-text);
  }
  /* Old figures step back until the next answer. */
  .stale .figure strong,
  .stale .spark {
    opacity: 0.55;
  }
  @media (max-width: 700px) {
    .traces {
      grid-template-columns: repeat(2, minmax(0, 1fr));
      gap: var(--space-2);
    }
    .trace {
      padding: var(--space-3);
    }
    /* Three traces in two columns: the last takes the row. */
    .trace:last-child:nth-child(odd) {
      grid-column: 1 / -1;
    }
  }
</style>
