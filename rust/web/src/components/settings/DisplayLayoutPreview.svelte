<script lang="ts">
  import Icon from '../Icon.svelte';

  // What `virtual_display_layout` does to the screens: the PC's monitors, the streamed screen, which
  // one Windows treats as the main one, and whether the mouse can cross between them.
  let { value }: { value: string } = $props();

  const layout = $derived.by(() => {
    switch (value) {
      case 'extended':
        return { monitorsOn: true, streamMain: false, apart: false };
      case 'extended_primary':
        return { monitorsOn: true, streamMain: true, apart: false };
      case 'extended_isolated':
        return { monitorsOn: true, streamMain: false, apart: true };
      case 'extended_primary_isolated':
        return { monitorsOn: true, streamMain: true, apart: true };
      default:
        return { monitorsOn: false, streamMain: true, apart: false };
    }
  });

  const summary = $derived.by(() => {
    if (!layout.monitorsOn) return 'Your monitors turn off, and games open on the stream.';
    const where = layout.streamMain
      ? 'Your monitors stay on, and games open on the stream.'
      : 'Your monitors stay on, and games may open there instead of on the stream.';
    return `${where} ${layout.apart ? 'The mouse stays off the streamed screen.' : 'The mouse moves between the screens.'}`;
  });
</script>

{#snippet picture()}
  <svg viewBox="0 0 112 67" preserveAspectRatio="none">
    <path class="sky" d="M0 0h112v67H0z" />
    <path class="far" d="M38 14 60 67H112L82 26z" />
    <path class="near" d="M0 67 38 14 60 67z" />
    <path class="light" d="M82 26 60 67H92z" />
  </svg>
{/snippet}

<div class="preview" data-layout={value || 'exclusive'}>
  <div class="screens">
    <div class="side">
      <div class="screen pc" aria-hidden="true">
        {#if layout.monitorsOn}{@render picture()}{:else}<span class="dark"><Icon name="power" size={16} /></span>{/if}
      </div>
      <p><strong>PC monitors</strong><span>{!layout.monitorsOn ? 'Off' : layout.streamMain ? 'On' : 'On, main screen'}</span></p>
    </div>
    <div class="between" class:apart={layout.apart} aria-hidden="true">
      {#if layout.monitorsOn && !layout.apart}<Icon name="chevron" size={16} /><Icon name="chevron" size={16} />{/if}
    </div>
    <div class="side">
      <div class="screen stream" aria-hidden="true">{@render picture()}</div>
      <p><strong>Stream</strong><span>{layout.streamMain ? 'Main screen' : 'Second screen'}</span></p>
    </div>
  </div>
  <p class="caption">{summary}</p>
</div>

<style>
  .preview {
    display: grid;
    gap: var(--space-3);
    margin-top: var(--space-3);
  }
  .screens {
    display: flex;
    align-items: flex-start;
    gap: var(--space-2);
  }
  .side {
    display: grid;
    flex: 0 1 120px;
    justify-items: center;
    gap: var(--space-4);
    min-width: 0;
    text-align: center;
  }
  .screen {
    position: relative;
    display: grid;
    inline-size: 100%;
    aspect-ratio: 16 / 10;
    padding: 3px;
    border-radius: var(--radius-sm);
    background: var(--line-strong);
  }
  .screen svg,
  .dark {
    display: block;
    inline-size: 100%;
    block-size: 100%;
    border-radius: var(--radius-xs);
  }
  .dark {
    display: grid;
    place-items: center;
    background: var(--bg);
    color: var(--muted);
  }
  /* The desktop is grey, the stream is the brand's stone. */
  .sky { fill: var(--control); }
  .far { fill: var(--control-hover); }
  .near { fill: var(--line); }
  .light { fill: var(--sunken); }
  .stream .sky { fill: var(--accent-strong); }
  .stream .far { fill: var(--accent); }
  .stream .near { fill: color-mix(in srgb, var(--accent-strong) 78%, var(--media-black)); }
  .stream .light { fill: var(--media-accent-text); }
  /* A foot makes it a monitor; the stream can be any device. */
  .pc::after {
    position: absolute;
    inset-block-start: 100%;
    justify-self: center;
    inline-size: 36%;
    block-size: 7px;
    background: linear-gradient(var(--line-strong), var(--line-strong)) center / 28% 100% no-repeat,
      linear-gradient(var(--line-strong), var(--line-strong)) bottom / 100% 3px no-repeat;
    content: '';
  }
  .side p {
    display: grid;
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
  }
  .side strong {
    font-weight: var(--weight-medium);
  }
  .side span {
    color: var(--muted);
  }
  /* Without its own colours the screen needs an edge. */
  @media (forced-colors: active) {
    .screen {
      border: 1px solid CanvasText;
    }
  }
  /* The gap the mouse crosses, or the wall that stops it. */
  .between {
    display: grid;
    grid-auto-flow: column;
    place-content: center;
    inline-size: 40px;
    block-size: 75px;
    color: var(--ink-2);
  }
  .between :global(svg:first-child) {
    margin-inline-end: calc(-1 * var(--space-1-5));
    transform: rotate(180deg);
  }
  .apart::before {
    inline-size: 2px;
    block-size: 72px;
    border-radius: var(--radius-pill);
    background: var(--line-strong);
    content: '';
  }
  .caption {
    max-width: 60ch;
    color: var(--muted);
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
  }
</style>
