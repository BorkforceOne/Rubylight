<script lang="ts">
  /**
   * Stream DVR while a device streams: the state in a word, how much replay is ready or how long
   * the recording runs, and Save clip and Start or Stop recording. When clips are unavailable the
   * buttons stay in place, disabled, under the reason in plain words (with the setting's link when
   * it is off). The page polls `GET /api/dvr` and passes it in; this part only lays it out.
   */
  import Button from '../Button.svelte';
  import LoadState from '../LoadState.svelte';
  import Panel from '../Panel.svelte';
  import StatusPill from '../StatusPill.svelte';
  import DvrMeter from './DvrMeter.svelte';
  import type { ConsoleDvrStatus } from '../../lib/api';
  import {
    DVR_SETTING_HREF,
    bufferShare,
    canRecord,
    canSave,
    clock,
    liveLine,
    liveStatus,
    reasonText,
  } from './dvr-view';

  let {
    dvr,
    error = '',
    saving = false,
    recordingBusy = false,
    onsave,
    onrecord,
    onretry,
  }: {
    dvr: ConsoleDvrStatus | null;
    error?: string;
    /** A Save clip request is on its way. */
    saving?: boolean;
    /** A Start or Stop recording request is on its way. */
    recordingBusy?: boolean;
    onsave: () => void;
    onrecord: (action: 'start' | 'stop') => void;
    onretry: () => Promise<void>;
  } = $props();

  const pill = $derived(dvr ? liveStatus(dvr) : null);
  const recording = $derived(!!dvr && (dvr.recording || dvr.state === 'recording'));
  const saveable = $derived(!!dvr && canSave(dvr));
  const recordable = $derived(!!dvr && canRecord(dvr));
  /** Why the buttons are disabled, for their tooltip; nothing while they work. */
  const why = $derived(dvr && !saveable ? (dvr.enabled ? reasonText(dvr.reason) : reasonText('disabled')) : '');
  const tone = $derived(dvr?.state === 'error' ? 'danger' : dvr?.state === 'unsupported' ? 'warn' : '');
  const buffering = $derived(!!dvr && dvr.enabled && (dvr.state === 'armed' || dvr.state === 'recording' || dvr.state === 'saving'));
</script>

<Panel title="Instant Replay" description="Save the last moments of the stream, or record it, on this PC.">
  {#if dvr === null}
    <LoadState {error} what="Instant Replay" {onretry} />
  {:else}
    {#if error}<LoadState {error} what="Instant Replay" stale {onretry} />{/if}
    <div class="dvr-live" data-state={dvr.state}>
      <div class="state">
        {#if pill}<StatusPill status={pill.status} label={pill.label} />{/if}
        {#if recording}<span class="timer num" aria-label="Recording time">{clock(dvr.recording_elapsed_secs)}</span>{/if}
        <p class={tone} role="status">{dvr.enabled ? liveLine(dvr) : reasonText('disabled')}</p>
      </div>

      <div class="actions">
        {#if !dvr.enabled}<Button size="sm" href={DVR_SETTING_HREF}>Open the Instant Replay setting</Button>{/if}
        <Button
          variant="primary"
          icon="film"
          busy={saving || dvr.state === 'saving'}
          disabled={!saveable || saving}
          title={why || undefined}
          onclick={onsave}
        >
          Save clip
        </Button>
        {#if recording}
          <Button icon="stop" busy={recordingBusy} disabled={recordingBusy} onclick={() => onrecord('stop')}>Stop recording</Button>
        {:else}
          <Button
            icon="record"
            busy={recordingBusy}
            disabled={!recordable || recordingBusy}
            title={why || undefined}
            onclick={() => onrecord('start')}
          >
            Start recording
          </Button>
        {/if}
      </div>

      {#if buffering}
        <div class="buffer">
          <DvrMeter
            label="Replay buffer"
            text={`${Math.min(dvr.ring_buffered_secs, dvr.ring_capacity_secs)} s of ${dvr.ring_capacity_secs} s`}
            share={bufferShare(dvr)}
            tone={recording ? 'live' : 'neutral'}
            bare
          />
        </div>
      {/if}
    </div>
  {/if}
</Panel>

<style>
  .dvr-live {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-4) var(--space-5);
    min-width: 0;
  }
  .state {
    display: grid;
    flex: 1 1 340px;
    justify-items: start;
    gap: var(--space-1);
    min-width: 0;
  }
  .timer {
    font-size: var(--text-xl);
    font-weight: var(--weight-bold);
    letter-spacing: var(--tracking-tight);
    line-height: var(--leading-tight);
  }
  p {
    max-width: 64ch;
    color: var(--ink-2);
  }
  .warn {
    color: var(--warn);
  }
  .danger {
    color: var(--danger);
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
  }
  /* Both buttons stay on one line of a small phone. */
  @media (max-width: 520px) {
    .actions > :global(.button) {
      flex: 1 1 auto;
      padding-inline: var(--space-3);
    }
    .actions {
      width: 100%;
    }
  }
  .buffer {
    flex: 1 0 100%;
  }
</style>
