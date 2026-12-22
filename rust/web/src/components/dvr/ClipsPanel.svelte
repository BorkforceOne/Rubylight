<script lang="ts">
  /**
   * The saved clips section of the Clips page: how many and how much space they take (a warning
   * with a bar from 90%), the list or its empty state, then the folder. The page loads and acts;
   * this part lays it out.
   */
  import Button from '../Button.svelte';
  import CopyButton from '../CopyButton.svelte';
  import EmptyState from '../EmptyState.svelte';
  import LoadState from '../LoadState.svelte';
  import Panel from '../Panel.svelte';
  import ClipsTable from './ClipsTable.svelte';
  import DvrMeter from './DvrMeter.svelte';
  import type { App, ClipSummary, ConsoleDvrStatus } from '../../lib/api';
  import { DVR_QUOTA_HREF, quotaNearFull, quotaShare, quotaText } from './dvr-view';

  let {
    clips,
    apps = null,
    error = '',
    quota,
    dvr = null,
    more = false,
    deleting = null,
    loadingMore = false,
    onpreview,
    ondelete,
    onmore,
    onretry,
  }: {
    /** Newest first; null until the first load. */
    clips: ClipSummary[] | null;
    /** The library, for the games' covers. */
    apps?: App[] | null;
    error?: string;
    quota: { used: number; limit: number };
    /** For the clips folder and whether Instant replay is on. */
    dvr?: ConsoleDvrStatus | null;
    more?: boolean;
    deleting?: string | null;
    loadingMore?: boolean;
    onpreview: (clip: ClipSummary) => void;
    ondelete: (clip: ClipSummary) => void;
    onmore: () => void;
    onretry: () => Promise<void>;
  } = $props();

  const nearFull = $derived(quotaNearFull(quota.used, quota.limit));
  const summary = $derived(
    clips
      ? `${clips.length}${more ? '+' : ''} ${clips.length === 1 ? 'clip' : 'clips'}, ${quotaText(quota.used, quota.limit)}`
      : undefined,
  );
</script>

<Panel title="Saved clips" description={summary} flush>
  {#if nearFull || (dvr?.clips_dir && !dvr.clips_dir_available)}
    <div class="storage">
      {#if nearFull}
        <DvrMeter label="Space for clips" text={quotaText(quota.used, quota.limit)} share={quotaShare(quota.used, quota.limit)} tone="warn" />
        <div class="advice">
          <p>Clips almost fill their space. The oldest replays are deleted to make room for new ones; recordings are kept.</p>
          <Button size="sm" href={DVR_QUOTA_HREF}>Change the space for clips</Button>
        </div>
      {/if}
      {#if dvr?.clips_dir && !dvr.clips_dir_available}
        <p class="danger">This PC cannot reach the clips folder. Check that its drive is connected, or change the Clips folder in Settings › Picture.</p>
      {/if}
    </div>
  {/if}
  {#if clips === null}
    <div class="pad"><LoadState {error} what="the saved clips" {onretry} /></div>
  {:else}
    {#if error}<div class="pad"><LoadState {error} what="the saved clips" stale {onretry} /></div>{/if}
    {#if clips.length === 0}
      <EmptyState icon="film" title="No clips yet">
        <p>
          {#if dvr && !dvr.enabled}
            Turn on Instant Replay, then press Save clip here or in Nightjar's Control Center while you play.
          {:else}
            Press Save clip here or in Nightjar's Control Center while you play; clips and recordings show here.
          {/if}
        </p>
      </EmptyState>
    {:else}
      <ClipsTable
        {clips}
        {apps}
        {deleting}
        {more}
        {loadingMore}
        {onpreview}
        {ondelete}
        {onmore}
      />
    {/if}
    {#if dvr?.clips_dir}
      <p class="folder">
        Saved in <code>{dvr.clips_dir}</code>
        <CopyButton value={dvr.clips_dir} label="Copy the clips folder" />
      </p>
    {/if}
  {/if}
</Panel>

<style>
  .storage {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-4) var(--inset);
    border-bottom: 1px solid var(--line);
    font-size: var(--text-sm);
  }
  .advice {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-3) var(--space-4);
  }
  .advice p {
    flex: 1 1 28ch;
    max-width: 70ch;
    color: var(--ink-2);
  }
  .danger {
    color: var(--danger);
  }
  .folder {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    min-width: 0;
    padding: var(--space-1) var(--inset);
    border-top: 1px solid var(--line);
    color: var(--muted);
    font-size: var(--text-sm);
  }
  .folder code {
    overflow-wrap: anywhere;
    min-width: 0;
    color: var(--ink-2);
  }
  .pad {
    padding: var(--space-4) var(--inset);
  }
</style>
