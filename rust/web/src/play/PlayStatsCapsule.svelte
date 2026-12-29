<script lang="ts">
  /**
   * The play page's stats capsule: frame rate, bitrate, round trip and codec in a corner of the
   * picture, in tabular figures so nothing jumps as they change.
   *
   * Opaque media tokens and no blur: it sits over live video. The numbers are the browser's own
   * (`lib/webrtc/stats.ts`); a dash stands for one it does not have yet.
   */
  import { onDestroy } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import { CODECS } from '../lib/webrtc/client';
  import { statText, type StreamStats } from '../lib/webrtc/stats';

  let {
    stats,
    codec,
    oncopy,
  }: {
    stats: StreamStats | null;
    /** What the page asked for, until the browser names what it decodes. */
    codec: string;
    /** Optional 1-click copy diagnostics action (copies metrics only, zero IDs or tokens). */
    oncopy?: () => Promise<boolean | void> | boolean | void;
  } = $props();

  let copied = $state(false);
  let copyTimer: ReturnType<typeof setTimeout> | undefined;

  /** The browser says "H265"; the page says HEVC everywhere else. */
  const named = (raw: string) => CODECS.find((known) => known.mimeType === `video/${raw.toLowerCase()}`)?.name ?? raw;
  const picture = $derived(stats?.width && stats.height ? `${stats.codec ? named(stats.codec) : codec} ${stats.width} × ${stats.height}` : codec);

  async function handleCopy() {
    if (!oncopy) return;
    try {
      const result = await oncopy();
      if (result === false) return;
      copied = true;
      clearTimeout(copyTimer);
      copyTimer = setTimeout(() => (copied = false), 1800);
    } catch {
      copied = false;
    }
  }

  onDestroy(() => {
    clearTimeout(copyTimer);
  });
</script>

<!-- It changes every second: a screen reader reads it when asked, not as it ticks. -->
<dl class="capsule" class:copies={oncopy} aria-label="Stream statistics" aria-live="off">
  <div>
    <dt>fps</dt>
    <dd>{statText(stats?.fps ?? null)}</dd>
  </div>
  <div>
    <dt>Mbps</dt>
    <dd>{statText(stats?.mbps ?? null, 1)}</dd>
  </div>
  <div>
    <dt>RTT</dt>
    <dd>{statText(stats?.rttMs ?? null)}<span class="unit">ms</span></dd>
  </div>
  <div class="picture">
    <dt class="visually-hidden">Picture</dt>
    <dd>{picture}</dd>
  </div>
  {#if oncopy}
    <div class="copy-slot">
      <dt class="visually-hidden">Diagnostics</dt>
      <dd>
        <button
          type="button"
          class="copy-btn"
          aria-label={copied ? 'Copied diagnostics' : 'Copy diagnostics'}
          title={copied ? 'Copied diagnostics' : 'Copy diagnostics'}
          onclick={handleCopy}
        >
          <Icon name={copied ? 'check' : 'copy'} size={16} />
        </button>
      </dd>
    </div>
  {/if}
</dl>
{#if oncopy}
  <span class="visually-hidden" role="status">{copied ? 'Copied stream diagnostics.' : ''}</span>
{/if}

<style>
  .capsule {
    position: absolute;
    top: max(var(--space-3), env(safe-area-inset-top));
    inset-inline-start: var(--space-3);
    z-index: var(--z-raised);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0 1.1em;
    max-width: calc(100% - 2 * var(--space-3));
    min-height: 2.6em;
    margin: 0;
    padding-inline: 1em;
    border-radius: var(--radius);
    background: var(--media-panel);
    box-shadow: var(--media-edge), var(--media-shadow);
    color: var(--media-ink);
    font-size: 0.7em;
    font-variant-numeric: tabular-nums;
    pointer-events: none;
  }
  @media (max-width: 600px) {
    .capsule {
      top: max(var(--space-6), calc(env(safe-area-inset-top) + var(--space-5)));
    }
  }
  .capsule > div {
    display: flex;
    align-items: baseline;
    gap: 0.4em;
    line-height: 2.6;
    white-space: nowrap;
  }
  dt {
    color: var(--media-idle);
  }
  dd {
    margin: 0;
    font-weight: var(--weight-bold);
  }
  .unit {
    margin-inline-start: 0.2em;
    color: var(--media-idle);
    font-weight: var(--weight-regular);
  }
  .picture dd {
    color: var(--media-ink-2);
    font-weight: var(--weight-medium);
  }
  /* The button has the end of the first line, so it is never left alone on a line of its own. */
  .copies {
    min-height: var(--control-height);
    padding-inline-end: var(--control-height);
  }
  .copies > .copy-slot {
    position: absolute;
    inset-block-start: 0;
    inset-inline-end: 0;
    line-height: 1;
  }
  .copy-btn {
    display: grid;
    place-items: center;
    min-width: 44px;
    min-height: 44px;
    padding: 0;
    border: 0;
    border-radius: var(--radius);
    background: none;
    color: var(--media-ink-2);
    pointer-events: auto;
    cursor: pointer;
  }
  .copy-btn:hover {
    color: var(--media-ink);
  }
  .copy-btn:focus-visible {
    outline: var(--focus-width) solid var(--media-focus);
    outline-offset: -3px;
  }
</style>
