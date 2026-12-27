<script lang="ts">
  import FailureText from '../FailureText.svelte';
  import Button from '../Button.svelte';
  import { returnFocus } from '../../lib/design/focus';

  let {
    pending,
    invalid,
    saving,
    saved,
    restarting,
    saveError = '',
    content,
    onreview,
    ondiscard,
    onsave,
    onrestart,
    ondismiss,
  }: {
    /** Unsaved changes, invalid drafts included. */
    pending: number;
    invalid: number;
    saving: boolean;
    /** Saved, and some of it applies after a restart. */
    saved: boolean;
    restarting: boolean;
    /** Keep a refusal alongside the draft until the user can retry. */
    saveError?: string;
    /** The settings, which take the focus of a button that goes away. */
    content?: HTMLElement;
    onreview: () => void;
    ondiscard: () => void;
    onsave: () => void;
    onrestart: () => void;
    ondismiss: () => void;
  } = $props();

  /** Every button here can go away with what it did; the keyboard goes on in the settings, where they are scrolled to. */
  const toSettings = () => {
    content?.focus({ preventScroll: true });
    return null;
  };
  /** The button was off while it saved, which dropped the focus: a refused save gives it back for the retry. */
  let actions = $state<HTMLElement>();
  $effect(() => {
    if (saving || !saveError || document.activeElement !== document.body) return;
    actions?.querySelector<HTMLElement>('.primary')?.focus();
  });

  // The browser can tab to a field that is in the viewport but covered
  // by a sticky bar. Check after its own focus scroll, and when adding
  // the bar (or a save failure) changes the amount of visible space.
  function keepFocusVisible(bar: HTMLElement) {
    const root = bar.closest('main');
    let frame = 0;
    function reveal() {
      const target = document.activeElement;
      if (!(target instanceof HTMLElement) || !root?.contains(target) || bar.contains(target)) return;
      if (target.closest('dialog, .contents') || target === root) return;
      const field = target.getBoundingClientRect();
      const bottom = bar.getBoundingClientRect().top - 6;
      const header = document.querySelector('.topbar');
      const sections = target.closest('.content') && root.querySelector('nav.contents');
      const top = Math.max(
        header && getComputedStyle(header).position === 'sticky' ? header.getBoundingClientRect().bottom : 0,
        sections?.getBoundingClientRect().bottom ?? 0,
      ) + 6;
      // Keep the label, value and undo action together on screen. Long editors
      // (ROM profiles, lists) may be taller than the viewport, so follow the field.
      const row = target.closest('[data-setting]')?.getBoundingClientRect();
      const box = row && row.height <= bottom - top ? row : field;
      if (!box.height || box.height > bottom - top) return;
      if (box.bottom > bottom) window.scrollBy(0, Math.ceil(box.bottom - bottom));
      else if (box.top < top) window.scrollBy(0, Math.floor(box.top - top));
    }
    const schedule = () => {
      cancelAnimationFrame(frame);
      frame = requestAnimationFrame(reveal);
    };
    const observer = typeof ResizeObserver === 'function' ? new ResizeObserver(schedule) : null;
    observer?.observe(bar);
    root?.addEventListener('focusin', schedule);
    return {
      destroy() {
        cancelAnimationFrame(frame);
        root?.removeEventListener('focusin', schedule);
        observer?.disconnect();
      },
    };
  }
</script>

<!-- Always there, so a screen reader hears it change. Words inside a button are only part of its name. -->
<p class="visually-hidden" role="status">{pending > 0 ? 'This page has unsaved changes.' : saved ? 'Settings saved.' : ''}</p>
{#if pending > 0 || saved}
  <div class="save-bar" class:editing={pending > 0} use:keepFocusVisible>
    {#if pending > 0}
      {#if saveError}
        <div class="problem failure" role="alert"><FailureText title="Saving settings failed, but your edits are still here." detail={saveError} /></div>
      {/if}
      {@const review = invalid ? 'Review errors' : 'Review changes'}
      <button class="review" type="button" disabled={saving} onclick={onreview} aria-label={review} aria-describedby="pending-status">
        <span class="status" id="pending-status">
          <span>{pending} unsaved {pending === 1 ? 'change' : 'changes'}</span>
          {#if invalid}<span class="problem">{invalid} {invalid === 1 ? 'needs' : 'need'} correction</span>{/if}
        </span>
        <span class="review-label">{review}</span>
      </button>
      <div class="actions" bind:this={actions} use:returnFocus={toSettings}>
        <Button variant="ghost" disabled={saving} onclick={ondiscard}>Discard</Button>
        <Button variant="primary" busy={saving} disabled={invalid > 0} onclick={onsave}>{saveError ? 'Retry save' : 'Save changes'}</Button>
      </div>
    {:else}
      <p class="status">Saved. Some changes apply after Rubylight restarts.</p>
      <div class="actions" use:returnFocus={toSettings}>
        <Button icon="refresh" busy={restarting} onclick={onrestart}>Restart now</Button>
        <Button variant="ghost" icon="x" title="Dismiss" onclick={ondismiss}>
          <span class="visually-hidden">Dismiss</span>
        </Button>
      </div>
    {/if}
  </div>
{/if}

<style>
  .save-bar {
    position: sticky;
    bottom: calc(var(--dock-space, 0px) + var(--space-3));
    z-index: var(--z-bar);
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2) var(--space-4);
    padding: var(--space-3) var(--space-3) var(--space-3) var(--inset);
    border-radius: var(--radius-lg);
    background: var(--panel-raised);
    box-shadow: var(--edge), var(--shadow-raised);
  }
  .review {
    display: flex;
    min-width: 0;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3);
    background: none;
    border: 0;
    padding: 0;
    text-align: start;
    cursor: pointer;
    border-radius: var(--radius-sm);
  }
  .review-label {
    flex: none;
    color: var(--ink-2);
    font-weight: var(--weight-medium);
    text-decoration: underline;
    text-underline-offset: 3px;
  }
  .review:hover .review-label { color: var(--ink); }
  .status {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: var(--space-1) var(--space-2);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
  }
  .problem {
    color: var(--danger);
    font-weight: var(--weight-regular);
  }
  .failure {
    grid-column: 1 / -1;
    max-height: 18dvh;
    overflow-y: auto;
  }
  .actions {
    display: flex;
    gap: var(--space-2);
    flex-wrap: wrap;
  }
  @container settings-page (max-width: 700px) {
    .save-bar {
      bottom: calc(var(--dock-space, 0px) + var(--space-2));
      padding: var(--space-2) var(--space-2) var(--space-2) var(--space-4);
      gap: var(--space-1);
    }
    .save-bar :global(.button) { padding-inline: var(--space-2); }
    .review { flex-direction: column; align-items: start; justify-content: center; gap: 0; }
    .status, .review-label { font-size: var(--text-xs); }
    .review-label { color: var(--muted); }
    .actions { gap: var(--space-1); }
  }
  @container settings-page (max-width: 500px) {
    .save-bar { margin-inline: calc(-1 * var(--space-2)); }
    .save-bar:not(.editing) .actions { grid-column: 1 / -1; justify-content: flex-end; }
    .save-bar:not(.editing) .status { grid-column: 1 / -1; }
  }
  @container settings-page (max-width: 335px) {
    .save-bar.editing .actions {
      grid-column: 1 / -1;
      display: grid;
      grid-template-columns: minmax(0, 1fr) minmax(0, 1.4fr);
    }
    .review {
      grid-column: 1 / -1;
      flex-direction: row;
      align-items: center;
      justify-content: space-between;
      gap: var(--space-2);
    }
  }
  @media (max-height: 420px) {
    .save-bar { bottom: 0; padding-block: var(--space-1); }
    .failure { max-height: 12dvh; }
  }
</style>
