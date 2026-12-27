<script lang="ts">
  import { api, type ClipSummary } from '../../lib/api';
  import { marked } from '../../lib/format';
  import { link } from '../../lib/router.svelte';
  import { recentClips } from '../library/game-activity';
  import { clipLength, clipName, savedAt } from './dvr-view';
  import Icon from '../Icon.svelte';
  import ClipPreview from './ClipPreview.svelte';
  import ShareClip from './ShareClip.svelte';

  // Without a game this is Home, mounted when a stream ends.
  let { game, justFinished = false }: { game?: string; justFinished?: boolean } = $props();
  let clips = $state<ClipSummary[]>([]);
  let preview = $state<ClipSummary | null>(null);
  const title = $derived(game !== undefined ? 'Clips' : 'New clips');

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
    <div class="heading"><h2>{title}</h2><a href="/clips" use:link>All clips</a></div>
    <ul>
      {#each clips as clip (clip.id)}
        <li>
          <button type="button" class="preview" onclick={() => (preview = clip)}>
            <span class="film"><Icon name="play" size={18} /></span>
            <span><strong>{clipName(clip)}</strong><small>{savedAt(clip.created_unix_ms)} · {clipLength(clip.duration_ms)}</small></span>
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
  .heading a { display: inline-flex; align-items: center; min-height: var(--control-height); }
  ul { margin: 0; padding: 0; list-style: none; box-shadow: var(--edge); border-radius: var(--radius-lg); background: var(--panel); }
  li { padding: var(--space-3) var(--space-4); }
  li + li { border-top: 1px solid var(--line); }
  .preview { min-width: 0; display: flex; align-items: center; gap: var(--space-3); background: none; color: var(--ink); text-align: start; border: 0; padding: 0; cursor: pointer; }
  .preview:hover strong { text-decoration: underline; }
  .film { flex: none; display: grid; place-items: center; width: var(--control-height); height: var(--control-height); border-radius: var(--radius); background: var(--accent-soft); color: var(--accent); }
  strong, small { display: block; overflow-wrap: anywhere; }
  small { font-size: var(--text-sm); color: var(--muted); }
</style>
