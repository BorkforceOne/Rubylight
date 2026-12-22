<script lang="ts">
  /**
   * The saved clips, newest first: game and kind, when, length, picture (codec, HDR) and size, with
   * Preview, Download and Delete on each row and Show more for the next page. The page owns the
   * list and the actions; this part lays them out.
   */
  import Button from '../Button.svelte';
  import GameLabel from '../library/GameLabel.svelte';
  import Table from '../Table.svelte';
  import { keepRowFocus } from '../../lib/design/focus';
  import { clipDownloadUrl, type App, type ClipSummary } from '../../lib/api';
  import { clipLength, clipName, codecLabel, kindLabel, pictureText, savedAt, size } from './dvr-view';

  let {
    clips,
    apps,
    deleting = null,
    more = false,
    loadingMore = false,
    onpreview,
    ondelete,
    onmore,
  }: {
    clips: ClipSummary[];
    /** The library, for the games' covers. */
    apps: App[] | null;
    /** The id of the clip being deleted. */
    deleting?: string | null;
    /** The host has older clips past this page. */
    more?: boolean;
    loadingMore?: boolean;
    onpreview: (clip: ClipSummary) => void;
    ondelete: (clip: ClipSummary) => void;
    onmore: () => void;
  } = $props();
</script>

<Table caption="Saved clips, newest first" stack>
  <thead>
    <tr>
      <th>Clip</th>
      <th>Saved</th>
      <th>Length</th>
      <th>Picture</th>
      <th>Size</th>
      <th><span class="visually-hidden">Actions</span></th>
    </tr>
  </thead>
  <tbody {@attach keepRowFocus}>
    {#each clips as clip (clip.id)}
      <tr>
        <td class="clip">
          <GameLabel name={clipName(clip)} {apps}>{kindLabel(clip.kind)}{#if clip.recovered}{', '}<span class="recovered">recovered</span>{/if}</GameLabel>
        </td>
        <td class="num" data-label="Saved">{savedAt(clip.created_unix_ms)}</td>
        <td class="num" data-label="Length">{clipLength(clip.duration_ms)}</td>
        <td class="num" data-label="Picture">
          {pictureText(clip)}<span class="sub">{codecLabel(clip.codec)}{clip.hdr ? ', HDR' : ''}</span>
        </td>
        <td class="num" data-label="Size">{size(clip.size_bytes)}</td>
        <td>
          <div class="row-actions">
            <Button size="sm" icon="play" onclick={() => onpreview(clip)}>
              Preview<span class="visually-hidden">{` ${clipName(clip)}`}</span>
            </Button>
            <Button size="sm" variant="ghost" icon="download" title="Download" href={clipDownloadUrl(clip.id)}>
              <span class="visually-hidden">{`Download ${clipName(clip)}`}</span>
            </Button>
            <Button size="sm" variant="ghost" icon="trash" title="Delete" busy={deleting === clip.id} onclick={() => ondelete(clip)}>
              <span class="visually-hidden">{`Delete ${clipName(clip)}`}</span>
            </Button>
          </div>
        </td>
      </tr>
    {/each}
  </tbody>
</Table>
{#if clips.some((clip) => clip.recovered)}
  <p class="footnote">Recovered clips were kept from a recording this PC could not finish, such as when it shut down mid-recording.</p>
{/if}
{#if more}
  <div class="more">
    <Button busy={loadingMore} onclick={onmore}>Show older clips</Button>
  </div>
{/if}

<style>
  .clip {
    min-width: 180px;
  }
  .num {
    white-space: nowrap;
  }
  .recovered {
    color: var(--warn);
  }
  .row-actions {
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: var(--space-1);
  }
  /* Download and Delete are their icon alone: a square target each. */
  .row-actions > :global(.ghost) {
    width: var(--control-height);
    padding-inline: 0;
  }
  @container (max-width: 980px) {
    .row-actions {
      justify-content: flex-start;
    }
  }
  .footnote {
    padding: var(--space-3) var(--inset);
    border-top: 1px solid var(--line);
    color: var(--muted);
    font-size: var(--text-xs);
  }
  .more {
    display: flex;
    justify-content: center;
    padding: var(--space-4);
    border-top: 1px solid var(--line);
  }
</style>
