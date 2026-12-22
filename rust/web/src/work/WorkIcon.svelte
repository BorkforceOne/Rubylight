<script lang="ts" module>
  import type { IconName } from '../components/Icon.svelte';

  /** What only the browser desktop draws, on the same 24-pixel grid as components/Icon.svelte. */
  const paths = {
    keyboard: 'M3 6h18v12H3zM7 10h.01M10.3 10h.01M13.7 10h.01M17 10h.01M8 14h8',
    people: 'M9 11a3.5 3.5 0 1 0 0-7 3.5 3.5 0 0 0 0 7zM2.5 20a6.5 6.5 0 0 1 13 0M16 4.4a3.5 3.5 0 0 1 0 6.3M18.5 14.6a6.5 6.5 0 0 1 3 5.4',
    mic: 'M12 15a3 3 0 0 0 3-3V6a3 3 0 0 0-6 0v6a3 3 0 0 0 3 3zM5.5 11.5a6.5 6.5 0 0 0 13 0M12 18v3',
    pin: 'M9 4h6l-1 6 3 3v2H7v-2l3-3zM12 15v6',
  } as const;
  export type WorkIconName = IconName | keyof typeof paths;
</script>

<script lang="ts">
  import Icon from '../components/Icon.svelte';

  let { name, size = 18 }: { name: WorkIconName; size?: number } = $props();
  const own = $derived(paths[name as keyof typeof paths] as string | undefined);
</script>

{#if own}
  <svg
    width={size}
    height={size}
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.8"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <path d={own} />
  </svg>
{:else}
  <Icon name={name as IconName} {size} />
{/if}

<style>
  svg {
    flex: none;
    display: block;
  }
</style>
