<script lang="ts">
  /**
   * A search field: a quiet well with the magnifier in it, the same on every page. Escape empties it.
   * What people fill in and save stays an outlined `.input`.
   */
  import Icon from './Icon.svelte';

  let {
    value = $bindable(''),
    label,
    placeholder = label,
    onsearch,
    onkeydown,
  }: {
    value?: string;
    /** The field's name, read out; also the placeholder unless one is given. */
    label: string;
    placeholder?: string;
    /** After every change, typed or emptied. */
    onsearch?: () => void;
    onkeydown?: (event: KeyboardEvent) => void;
  } = $props();

  function keydown(event: KeyboardEvent) {
    if (event.isComposing) return;
    if (event.key === 'Escape' && value) {
      event.preventDefault();
      value = '';
      onsearch?.();
      return;
    }
    onkeydown?.(event);
  }
</script>

<div class="search-field">
  <Icon name="search" size={16} />
  <input type="search" aria-label={label} {placeholder} autocomplete="off" spellcheck="false" bind:value oninput={() => onsearch?.()} onkeydown={keydown} />
</div>

<style>
  .search-field {
    position: relative;
    min-width: 0;
    color: var(--muted);
  }
  .search-field > :global(svg) {
    position: absolute;
    inset-inline-start: calc(var(--space-3) + 2px);
    top: 50%;
    transform: translateY(-50%);
    pointer-events: none;
  }
  input {
    width: 100%;
    height: var(--control-height);
    padding-inline: calc(var(--space-7) - 8px) var(--space-3);
    border: 0;
    border-radius: var(--radius);
    background: var(--sunken);
    box-shadow: var(--edge);
    color: var(--ink);
    font-size: var(--text-sm);
    transition: background-color var(--duration-fast) var(--ease-standard);
  }
  input::placeholder {
    opacity: 1;
    color: var(--muted);
  }
  /* iOS zooms the page into a field smaller than 16 px. */
  @media (pointer: coarse) {
    input {
      font-size: var(--text);
    }
  }
  input:hover {
    background: var(--control);
  }
  input:focus {
    outline: var(--focus-width) solid var(--focus);
    outline-offset: 0;
  }
</style>
