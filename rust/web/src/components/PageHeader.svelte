<script lang="ts">
  import type { Snippet } from 'svelte';

  let { title, subtitle, actions, inline = false }: {
    title: string;
    subtitle?: string;
    actions?: Snippet;
    /** One short action: it stays beside the title on a phone too. */
    inline?: boolean;
  } = $props();
</script>

<!-- One rule on every page: actions sit on the title's line, centred on it, and
     the subtitle runs underneath. On a phone they move under the title and subtitle. -->
<header class="page-header" class:has-subtitle={subtitle} class:has-actions={actions && !inline}>
  <h1>{title}</h1>
  {#if subtitle}<p class="subtitle muted">{subtitle}</p>{/if}
  {#if actions}<div class="actions">{@render actions()}</div>{/if}
</header>

<style>
  .page-header {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto;
    /* The title's line is as tall as a button, so titles sit at one height with and without one. */
    grid-template-rows: minmax(var(--control-height), auto);
    grid-template-areas:
      'title actions'
      'subtitle subtitle';
    align-items: center;
    gap: var(--space-1) var(--space-4);
  }
  h1 {
    grid-area: title;
    min-width: 0;
  }
  .subtitle {
    grid-area: subtitle;
    max-width: 64ch;
    text-wrap: pretty;
  }
  .actions {
    grid-area: actions;
    display: flex;
    justify-content: flex-end;
    align-items: center;
    gap: var(--space-2);
    flex-wrap: wrap;
  }
  /* On a phone the actions always go under the title (and subtitle): beside it
     they would squeeze a long title into a column of syllables. */
  @media (max-width: 600px) {
    .page-header {
      grid-template-rows: none;
    }
    .page-header.has-actions {
      grid-template-columns: minmax(0, 1fr);
      grid-template-areas:
        'title'
        'actions';
    }
    .page-header.has-actions.has-subtitle {
      grid-template-areas:
        'title'
        'subtitle'
        'actions';
    }
    .has-actions .actions {
      justify-content: flex-start;
    }
    .has-actions.has-subtitle .actions {
      margin-top: var(--space-2);
    }
  }
</style>
