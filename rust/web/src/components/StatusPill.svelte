<script lang="ts" module>
  export type Status = 'idle' | 'ready' | 'streaming' | 'busy' | 'warning' | 'error' | 'offline';

  /** The word shown when the caller gives none: never colour alone. */
  export const statusLabels: Record<Status, string> = {
    idle: 'Idle',
    ready: 'Ready',
    streaming: 'Streaming',
    busy: 'Working',
    warning: 'Needs attention',
    error: 'Error',
    offline: 'Offline',
  };
</script>

<script lang="ts">
  import { liveMark } from '../lib/design/live';

  // The state of one thing (host, device, encoder, check) as a dot and a word.
  // Use Badge for tags and counts that are not states.
  // wrap: in a narrow column long words take a second line, where a pill in a row keeps to one.
  let { status, label, wrap = false }: { status: Status; label?: string; wrap?: boolean } = $props();
</script>

<span class="pill {status}" class:wrap data-status={status}>
  <span class="dot" class:live-mark={status === 'streaming'} use:liveMark={status === 'streaming'} aria-hidden="true"></span>
  {label ?? statusLabels[status]}
</span>

<style>
  /* A calm state is a dot and a word in the text. Only one that asks for a look gets a tint. */
  .pill {
    display: inline-flex;
    align-items: center;
    gap: var(--space-2);
    border-radius: var(--radius-pill);
    color: var(--ink-2);
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    line-height: var(--leading);
    white-space: nowrap;
  }
  .dot {
    width: 8px;
    height: 8px;
    flex: none;
    border-radius: 50%;
    background: var(--muted);
  }
  .wrap {
    align-items: start;
    gap: var(--space-1-5);
    min-width: 0;
    hyphens: auto;
    white-space: normal;
  }
  /* On the first line's middle, however many follow. */
  .wrap .dot {
    margin-block-start: calc((1lh - var(--space-2)) / 2);
  }
  .ready .dot,
  .streaming .dot {
    background: var(--ok);
  }
  .streaming {
    color: var(--ok);
  }
  .warning,
  .busy,
  .error {
    padding: 2px var(--space-3) 2px var(--space-2);
  }
  .warning,
  .busy {
    background: var(--warn-soft);
    color: var(--warn);
  }
  .error {
    background: var(--danger-soft);
    color: var(--danger);
  }
  .warning .dot,
  .busy .dot,
  .error .dot {
    background: currentColor;
  }
  .offline .dot {
    background: none;
    box-shadow: var(--ring-hollow);
  }
  .busy .dot {
    animation: pulse calc(var(--pulse-duration) / 2) ease-in-out infinite;
  }
  @keyframes pulse {
    50% {
      opacity: 0.35;
    }
  }
</style>
