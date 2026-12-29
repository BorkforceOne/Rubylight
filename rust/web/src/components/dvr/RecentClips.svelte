<script lang="ts">
  import { api, type App, type ClipSummary } from '../../lib/api';
  import { marked } from '../../lib/format';
  import { link } from '../../lib/router.svelte';
  import AppCover from '../library/AppCover.svelte';
  import { coverPath, coverStyle, coverVersion } from '../library/app';
  import { recentClips } from '../library/game-activity';
  import { clipLength, clipName, savedAt } from './dvr-view';
  import Icon from '../Icon.svelte';
  import ClipPreview from './ClipPreview.svelte';
  import ShareClip from './ShareClip.svelte';

  // Without a game this is Home, mounted when a stream ends.
  let { game, apps = null, justFinished = false }: {
    game?: string;
    /** The library, for each clip's cover. Without it a clip shows only the play mark. */
    apps?: readonly App[] | null;
    justFinished?: boolean;
  } = $props();
  let clips = $state<ClipSummary[]>([]);
  let preview = $state<ClipSummary | null>(null);
  const title = $derived(game !== undefined ? 'Clips' : 'New clips');
  const art = (app?: App) => (app?.uuid && coverPath(app) ? api.apps.coverUrl(app.uuid, coverVersion(coverPath(app))) : '');

  $effect(() => {
    const name = game;
    let current = true;
    const finishing = justFinished;
    let retry: ReturnType<typeof setTimeout> | undefined;
    let attempts = 0;
    clips = [];
    async function read() {
      try {
        const [list, history] = await Promise.all([
          marked(() => api.dvr.clips()),
          name !== undefined ? null : marked(() => api.sessions.history()),
        ]);
        if (!current) return;
        const found = name !== undefined ? (list.clips ?? []).filter(clip => clip.app_title === name)
          : recentClips(list.clips ?? [], history?.sessions ?? [], Date.now());
        clips = found.slice(0, 3);
        // Give the recorder time to close and index the final file. An idle
        // Home left open does not keep polling the DVR.
        if (finishing && attempts++ < 3) retry = setTimeout(read, 4000);
      } catch {
        // Older PCs can have a library but no DVR or session history.
      }
    }
    void read();
    return () => { current = false; clearTimeout(retry); };
  });
</script>

{#if clips.length}
  <section class="recent-clips" aria-label={title}>
    <div class="heading"><h2>{title}</h2><a class="section-link" href="/clips" use:link>All clips <Icon name="chevron" size={15} /></a></div>
    <ul>
      {#each clips as clip (clip.id)}
        {@const app = apps?.find((entry) => entry.name === clip.app_title)}
        <li>
          <button type="button" class="preview" onclick={() => (preview = clip)}>
            <!-- By its address, not its uuid: the page transition looks for the game's own cover, not this one. -->
            <span class="film" class:art={apps} aria-hidden="true">
              {#if apps}<AppCover name={clipName(clip)} src={art(app)} style={app ? coverStyle(app) : ''} />{/if}
              <Icon name="play" size={18} />
            </span>
            <span class="words">
              <strong>{clipName(clip)}</strong>
              <small class="dots"><span>{savedAt(clip.created_unix_ms)}</span><span class="length">{clipLength(clip.duration_ms)}</span></small>
            </span>
          </button>
          <ShareClip {clip} />
        </li>
      {/each}
    </ul>
  </section>
  <ClipPreview bind:clip={preview} />
{/if}

<style>
  .recent-clips { display: grid; gap: var(--space-2); min-width: 0; }
  .heading, li { display: flex; align-items: center; justify-content: space-between; gap: var(--space-3); }
  h2 { font-size: var(--text-lg); }
  ul { margin: 0; padding: 0; list-style: none; box-shadow: var(--edge), var(--shadow); border-radius: var(--radius-lg); background: var(--panel); }
  li { padding: var(--space-3) var(--inset); }
  li + li { border-top: 1px solid var(--line); }
  .preview { flex: 1; min-width: 0; display: flex; align-items: center; gap: var(--space-4); background: none; color: var(--ink); text-align: start; border: 0; border-radius: var(--radius); padding: 0; cursor: pointer; }
  .film { position: relative; flex: none; display: grid; place-items: center; width: 48px; height: 48px; overflow: hidden; border-radius: var(--radius); background: var(--control); color: var(--ink); transition: background var(--duration-fast); }
  .film > :global(*) { grid-area: 1 / 1; }
  .film > :global(svg) { z-index: var(--z-base); }
  .film > :global(svg path) { fill: currentColor; }
  .preview:hover .film { background: var(--control-hover); }
  /* The play mark stands on a shade of its own: it must read on the brightest cover. */
  .film.art { color: var(--media-ink); }
  .film.art::before { content: ''; grid-area: 1 / 1; width: 100%; height: 100%; z-index: var(--z-base); background: var(--media-scrim-soft); transition: background var(--duration-fast); }
  /* Deeper under the pointer, never lighter: on white art the mark needs all of it. */
  .preview:hover .film.art::before { background: var(--media-scrim); }
  .words { min-width: 0; }
  strong { display: block; overflow-wrap: anywhere; font-weight: var(--weight-semibold); }
  small { font-size: var(--text-sm); color: var(--muted); }
  .length { white-space: nowrap; }
</style>
