<script module lang="ts">
  import type { PrivacyCurtainMode, PrivacyCurtainStatus } from '../../lib/api';

  export function confirmedMode(status: PrivacyCurtainStatus | null): PrivacyCurtainMode | null {
    if (!status) return null;
    if (status.mode === 'off') return status.active ? null : 'off';
    const legacy = status.monitors_total === undefined && status.coverage_complete === undefined;
    const complete = status.coverage_complete && status.monitors_total === status.monitors_covered;
    return status.active && status.monitors_covered > 0 && (legacy || complete) ? status.mode : null;
  }
</script>

<script lang="ts">
  /**
   * The privacy curtain over this PC's own monitors, switched while a device streams.
   */
  import { api } from '../../lib/api';
  import { failed, notify } from '../../lib/feedback.svelte';

  const MODES: readonly { id: PrivacyCurtainMode; label: string }[] = [
    { id: 'off', label: 'Off' },
    { id: 'blank', label: 'Blank' },
    { id: 'poster', label: 'Poster' },
  ];

  let {
    curtain = null,
    onchange,
  }: {
    curtain?: PrivacyCurtainStatus | null;
    onchange?: () => void;
  } = $props();

  let busy = $state<PrivacyCurtainMode | 'dismiss' | null>(null);
  let override = $state<PrivacyCurtainStatus | null>(null);

  $effect(() => {
    // Clear optimistic state whenever the host poll delivers a fresh snapshot.
    void curtain;
    override = null;
  });

  const shown = $derived(override ?? curtain);
  const selected = $derived(confirmedMode(shown));
  const visible = $derived(Boolean(shown && (shown.can_toggle || shown.active)));

  async function setMode(mode: PrivacyCurtainMode) {
    if (!shown?.can_toggle || busy !== null || selected === mode) return;
    busy = mode;
    try {
      const next = await api.privacyCurtain.setMode(mode);
      override = next;
      if (mode !== 'off' && confirmedMode(next) !== mode) {
        notify('Privacy curtain failed. Coverage was not confirmed. Check the physical displays and try again.', 'danger');
      }
      onchange?.();
    } catch (error) {
      failed('Changing the privacy curtain failed', error);
    } finally {
      busy = null;
    }
  }

  async function dismiss() {
    if (!shown || busy !== null) return;
    busy = 'dismiss';
    try {
      const next = await api.privacyCurtain.dismiss();
      override = next;
      notify('Privacy curtain dismissed.', 'ok');
      onchange?.();
    } catch (error) {
      failed('Dismissing the privacy curtain failed', error);
    } finally {
      busy = null;
    }
  }
</script>

{#if visible && shown}
  <div class="curtain-bar" role="group" aria-label="Privacy curtain">
    <span class="curtain-title">
      <span class="curtain-label">Privacy curtain</span>
      {#if shown.mode !== 'off' && shown.monitors_total !== undefined}
        <span class="curtain-meta" class:incomplete={!selected}>
          {#if shown.monitors_total > 0}
            Monitors covered {shown.monitors_covered}/{shown.monitors_total}
          {:else}
            Coverage unconfirmed
          {/if}
        </span>
      {:else if shown.active && shown.monitors_covered > 0}
        <span class="curtain-meta">
          {shown.monitors_covered} {shown.monitors_covered === 1 ? 'display' : 'displays'}
        </span>
      {:else if shown.emergency_dismissed}
        <span class="curtain-meta">Dismissed</span>
      {/if}
      {#if shown.mode !== 'off' && shown.dismiss_shortcut !== undefined}
        <span class="curtain-meta">
          {#if shown.dismiss_shortcut}
            Dismiss curtain <kbd>{shown.dismiss_shortcut}</kbd>
          {:else}
            End the stream to dismiss the curtain.
          {/if}
        </span>
      {/if}
    </span>
    <div class="curtain-pills">
      <div class="curtain-modes">
        {#each MODES as item (item.id)}
          <button
            type="button"
            class="curtain-pill"
            class:active={selected === item.id}
            aria-pressed={selected === item.id}
            disabled={busy !== null || !shown.can_toggle}
            onclick={() => void setMode(item.id)}
          >
            {item.label}
          </button>
        {/each}
      </div>
      {#if shown.active || shown.monitors_covered > 0}
        <button
          type="button"
          class="curtain-pill dismiss"
          disabled={busy !== null}
          onclick={() => void dismiss()}
        >
          Dismiss
        </button>
      {/if}
    </div>
  </div>
{/if}

<style>
  .curtain-meta.incomplete { color: var(--danger); }
  .curtain-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2) var(--space-4);
    padding: var(--space-3) var(--space-3) var(--space-3) var(--inset);
    border-radius: var(--radius-lg);
    background: var(--panel);
    box-shadow: var(--edge), var(--shadow);
  }
  .curtain-title {
    display: inline-flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-3);
    min-width: 0;
  }
  .curtain-label {
    font-weight: var(--weight-semibold);
  }
  .curtain-meta {
    color: var(--muted);
    font-size: var(--text-xs);
    font-variant-numeric: tabular-nums;
  }
  .curtain-pills {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1);
  }
  /* The modes are one choice, so they share a track, like the theme's. */
  .curtain-modes {
    display: flex;
    flex-wrap: wrap;
    min-width: 0;
    border-radius: var(--radius);
    background: var(--sunken);
  }
  .curtain-pill {
    padding: var(--space-1) var(--space-4);
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: none;
    color: var(--ink-2);
    font-weight: var(--weight-medium);
    /* A narrow track wraps between words, never inside one. */
    overflow-wrap: normal;
    cursor: pointer;
  }
  @media (max-width: 520px) {
    /* All four on one row where the words fit: the track takes what the way out leaves. */
    .curtain-pills {
      flex: 1 1 100%;
    }
    .curtain-modes {
      flex: 1 1 auto;
    }
    /* Never narrower than its words: a mode that does not fit takes the next line. */
    .curtain-modes > .curtain-pill {
      flex: 1 0 auto;
    }
    .curtain-pill {
      padding-inline: var(--space-2);
    }
  }
  .curtain-pill:hover:not(:disabled):not(.active) {
    background: var(--control);
    color: var(--ink);
  }
  .curtain-pill:focus-visible {
    outline-offset: -2px;
  }
  .curtain-pill.active {
    background: var(--control-hover);
    color: var(--ink);
    font-weight: var(--weight-semibold);
  }
  .curtain-pill.dismiss {
    color: var(--danger);
  }
  .curtain-pill:disabled {
    color: var(--muted);
    cursor: default;
  }
</style>
