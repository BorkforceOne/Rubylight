<script lang="ts">
  import Icon from './Icon.svelte';

  let {
    label,
    onclick,
    compact = false,
    icon = 'x',
  }: {
    label: string;
    onclick: () => void;
    compact?: boolean;
    icon?: 'x' | 'trash';
  } = $props();
</script>

<button type="button" class="remove" class:compact aria-label={label} title="Remove" {onclick}>
  <Icon name={icon} size={15} />
</button>

<style>
  .remove {
    display: grid;
    place-items: center;
    width: var(--control-height);
    height: var(--control-height);
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: none;
    color: var(--muted);
    cursor: pointer;
  }
  .compact {
    width: 30px;
    height: 30px;
  }
  .remove:hover {
    background: var(--danger-soft);
    color: var(--danger);
  }
</style>
