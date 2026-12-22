<script lang="ts">
  import type { Snippet } from 'svelte';
  import { link } from '../lib/router.svelte';
  import Icon, { type IconName } from './Icon.svelte';

  let {
    variant = 'secondary',
    size = 'md',
    type = 'button',
    icon,
    href,
    disabled = false,
    busy = false,
    pressed,
    title,
    expanded,
    controls,
    onclick,
    children,
  }: {
    variant?: 'primary' | 'secondary' | 'danger' | 'ghost';
    size?: 'sm' | 'md';
    type?: 'button' | 'submit';
    icon?: IconName;
    href?: string;
    disabled?: boolean;
    busy?: boolean;
    pressed?: boolean;
    title?: string;
    /** For a button that opens or closes a region (aria-expanded). */
    expanded?: boolean;
    /** Id of the region `expanded` controls (aria-controls). */
    controls?: string;
    onclick?: (event: MouseEvent) => void;
    children?: Snippet;
  } = $props();
</script>

{#if href}
  <a class="button {variant} {size}" {href} {title} use:link download={href.startsWith('/api/') ? '' : undefined}>
    {#if icon}<Icon name={icon} size={size === 'sm' ? 15 : 17} />{/if}
    {@render children?.()}
  </a>
{:else}
  <button class="button {variant} {size}" {type} {title} disabled={disabled || busy} aria-busy={busy} aria-pressed={pressed} aria-expanded={expanded} aria-controls={controls} {onclick}>
    {#if busy}<span class="spinner" aria-hidden="true"></span>{:else if icon}<Icon
        name={icon}
        size={size === 'sm' ? 15 : 17}
      />{/if}
    {@render children?.()}
  </button>
{/if}

<style>
  .button {
    position: relative;
    display: inline-flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    /* Transparent, not absent: forced colours draw it. */
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: var(--control);
    color: var(--ink);
    font-weight: var(--weight-semibold);
    font-size: var(--text-sm);
    line-height: 1.3;
    padding: var(--space-2) calc(var(--space-4) + 2px);
    min-height: var(--control-height);
    cursor: pointer;
    text-decoration: none;
    max-width: 100%;
    white-space: normal;
    /* Wrap between words only: the page-wide "anywhere" would let a squeezed
       button break its label mid-word ("Brow se"). */
    overflow-wrap: break-word;
    text-align: center;
    transition:
      background var(--duration-fast) var(--ease-standard),
      color var(--duration-fast) var(--ease-standard),
      transform var(--duration-fast) var(--ease-standard);
  }
  /* A press nudges the button down a pixel: feedback without a layout shift. */
  .button:active:not(:disabled) {
    transform: translateY(1px);
  }
  .sm {
    padding: var(--space-2) calc(var(--space-3) + 2px);
  }
  .button:hover:not(:disabled) {
    background: var(--control-hover);
  }
  .primary {
    background: var(--accent);
    color: var(--accent-ink);
  }
  .primary:hover:not(:disabled) {
    background: var(--accent-strong);
  }
  /* Danger keeps the quiet fill until the pointer is on it: a list of devices isn't a row of alarms. */
  .danger {
    color: var(--danger);
  }
  .danger:hover:not(:disabled) {
    background: var(--danger-soft);
  }
  /* A switch in button form: ink while it is on, so the page's one ruby stays the action's. */
  .button[aria-pressed='true'] {
    background: var(--ink);
    color: var(--bg);
  }
  .button[aria-pressed='true']:hover:not(:disabled) {
    background: var(--ink-2);
  }
  .ghost {
    background: transparent;
    color: var(--ink-2);
  }
  .ghost:hover:not(:disabled) {
    background: var(--sunken);
    color: var(--ink);
  }
  /* Disabled is its own look, not a faded variant: a flat fill and muted text
     (4.5:1 on --sunken), the same for every variant. */
  .button:disabled:not([aria-busy='true']) {
    background: var(--sunken);
    color: var(--muted);
    cursor: not-allowed;
  }
  .ghost:disabled:not([aria-busy='true']) {
    background: transparent;
  }
  /* Busy keeps its variant, so a saving primary still reads as the action under way. */
  .button[aria-busy='true']:disabled {
    opacity: 0.85;
    cursor: progress;
  }
  .button :global(svg),
  .spinner {
    flex: none;
  }
  .spinner {
    width: 13px;
    height: 13px;
    border: 2px solid currentColor;
    border-right-color: transparent;
    border-radius: 50%;
    animation: spin var(--spin-duration) linear infinite;
  }
  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
