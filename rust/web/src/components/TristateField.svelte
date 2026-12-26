<script lang="ts" module>
  /** Empty inherits the host setting. */
  export type Tristate = '' | 'on' | 'off';
</script>

<script lang="ts">
  import type { Snippet } from 'svelte';
  import Field from './Field.svelte';

  let {
    id,
    label,
    hint,
    value = $bindable(),
    children,
  }: {
    id: string;
    label: string;
    hint?: string;
    value: Tristate;
    /** A hint with a link, in place of plain text. */
    children?: Snippet;
  } = $props();
</script>

<Field {label} {id} {hint}>
  <select {id} class="select" aria-describedby={children ? `${id}-hint` : undefined} bind:value>
    <option value="">Use the host setting</option>
    <option value="on">On</option>
    <option value="off">Off</option>
  </select>
  {@render children?.()}
</Field>
