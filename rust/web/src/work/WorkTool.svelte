<script lang="ts">
  /**
   * One quiet button of the bar: an icon, with its name (and one short fact) under it on hover and
   * keyboard focus. The name is the button's words, so screen readers and tests read the same one.
   */
  import WorkIcon, { type WorkIconName } from './WorkIcon.svelte';

  let {
    icon,
    name,
    fact,
    pressed,
    expanded,
    controls,
    count = 0,
    dot = false,
    tone,
    edge,
    onclick,
  }: {
    icon: WorkIconName;
    name: string;
    /** A short fact under the name: a shortcut, or what stays as it is. */
    fact?: string;
    pressed?: boolean;
    expanded?: boolean;
    controls?: string;
    count?: number;
    /** Something new waits behind the button; `name` says what. */
    dot?: boolean;
    tone?: 'warn';
    /** The tip keeps to this side, for a button at the bar's end. */
    edge?: 'end';
    onclick: () => void;
  } = $props();

  const factId = $props.id();
</script>

<span class="tool" class:end={edge === 'end'}>
  <button
    type="button"
    class:warn={tone === 'warn'}
    class:open={expanded}
    aria-pressed={pressed}
    aria-expanded={expanded}
    aria-controls={controls}
    aria-describedby={fact ? factId : undefined}
    {onclick}
  >
    <WorkIcon name={icon} size={20} />
    <span class="visually-hidden">{name}</span>
    {#if count > 0}<span class="count num" aria-hidden="true">{count}</span>{:else if dot}<span class="dot" aria-hidden="true"></span>{/if}
  </button>
  <span class="tip" aria-hidden="true">
    {name}
    {#if fact}<span class="fact" id={factId}>{fact}</span>{/if}
  </span>
</span>

<style>
  .tool {
    position: relative;
    display: grid;
    flex: none;
  }
  button {
    position: relative;
    display: grid;
    place-items: center;
    width: var(--control-height);
    height: var(--control-height);
    padding: 0;
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: none;
    color: var(--ink-2);
    cursor: pointer;
    transition:
      background var(--duration-fast) var(--ease-standard),
      color var(--duration-fast) var(--ease-standard);
  }
  button:hover,
  button.open {
    background: var(--control);
    color: var(--ink);
  }
  button[aria-pressed='true'] {
    background: var(--ink);
    color: var(--bg);
  }
  button.warn {
    color: var(--warn);
  }
  .count,
  .dot {
    position: absolute;
    inset-block-start: 3px;
    inset-inline-end: 3px;
    border-radius: var(--radius-pill);
    background: var(--ink);
    /* A gap in the bar's own colour, so the mark stands off the icon. */
    outline: 2px solid var(--panel-raised);
  }
  .count {
    min-width: 17px;
    padding-inline: var(--space-1);
    color: var(--bg);
    font-size: 0.72rem;
    font-weight: var(--weight-bold);
    line-height: 17px;
    text-align: center;
  }
  .dot {
    inset-block-start: 8px;
    inset-inline-end: 8px;
    width: 8px;
    height: 8px;
  }
  .tip {
    position: absolute;
    top: calc(100% + var(--space-3));
    left: 50%;
    z-index: var(--z-raised);
    display: none;
    justify-items: center;
    width: max-content;
    max-width: 16rem;
    padding: var(--space-1-5) var(--space-3);
    transform: translateX(-50%);
    border-radius: var(--radius-sm);
    background: var(--ink);
    color: var(--bg);
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    line-height: var(--leading-snug);
    text-align: center;
    pointer-events: none;
  }
  .end .tip {
    left: auto;
    inset-inline-end: 0;
    transform: none;
  }
  .fact {
    font-weight: var(--weight-regular);
  }
  button:focus-visible + .tip {
    display: grid;
  }
  @media (hover: hover) {
    button:hover + .tip {
      display: grid;
    }
  }
  /* An open menu hangs where the tip would. */
  button.open + .tip {
    display: none;
  }
  @media (forced-colors: active) {
    button[aria-pressed='true'] {
      outline: 2px solid Highlight;
    }
    .tip {
      border: 1px solid CanvasText;
    }
  }
</style>
