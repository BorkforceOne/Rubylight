<script lang="ts">
  /** The shell's theme choice: System, Light and Dark as a segmented control. The shell keeps the choice. */
  import Icon, { type IconName } from '../Icon.svelte';
  import type { Theme } from '../../lib/theme';

  interface Props {
    theme: Theme;
    onchange: (theme: Theme) => void;
  }
  let { theme, onchange }: Props = $props();

  const themes: { value: Theme; label: string; icon: IconName }[] = [
    { value: 'system', label: 'System', icon: 'monitor' },
    { value: 'light', label: 'Light', icon: 'sun' },
    { value: 'dark', label: 'Dark', icon: 'moon' },
  ];
</script>

<div class="theme" role="group" aria-label="Theme">
  {#each themes as option (option.value)}
    <button
      type="button"
      aria-pressed={theme === option.value}
      aria-label="{option.label} theme"
      title="Theme: {option.label}"
      onclick={() => onchange(option.value)}
    >
      <Icon name={option.icon} size={17} />
      <span class="word">{option.label}</span>
    </button>
  {/each}
</div>

<style>
  .theme {
    container-type: inline-size;
    flex: none;
    display: grid;
    grid-template-columns: repeat(3, minmax(var(--control-height), 1fr));
    border-radius: var(--radius);
    background: var(--sunken);
  }
  /* The words where they fit; in the rail's narrow menu the tooltip has them. */
  .word {
    display: none;
  }
  @container (min-width: 280px) {
    .word {
      display: inline;
    }
  }
  button {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: var(--space-2);
    font-weight: var(--weight-medium);
    height: var(--control-height);
    padding: 0;
    border: 0;
    border-radius: var(--radius);
    background: none;
    color: var(--muted);
    cursor: pointer;
    transition:
      background var(--duration-fast),
      color var(--duration-fast);
  }
  button:hover {
    color: var(--ink);
  }
  button:focus-visible {
    outline-offset: -2px;
  }
  button[aria-pressed='true'] {
    background: var(--control-hover);
    color: var(--ink);
  }
</style>
