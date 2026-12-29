<script lang="ts">
  import type { Config, Metadata } from '../../lib/api';
  import { schema } from '../../lib/settings-schema';
  import Button from '../Button.svelte';
  import { pictureRoute } from './routing';

  let { values, metadata, onautomatic }: {
    values: Config; metadata?: Metadata | null; onautomatic: () => void;
  } = $props();

  function label(key: string, value: string) {
    const control = schema.settings.find(item => item.key === key)?.control;
    return control?.kind === 'select' ? control.options.find(option => option.value === value)?.label ?? value : value;
  }
  const route = $derived(pictureRoute(values, metadata));
</script>

<div class="preview" aria-live="polite">
  <strong>Host preview</strong>
  <dl>
    <div><dt>Streamed display</dt><dd>{route.display}</dd></div>
    <div><dt>Capture method</dt><dd>{label('capture', route.capture)}</dd></div>
    <div><dt>Graphics card</dt><dd>{route.gpu}</dd></div>
    <div><dt>Video encoder</dt><dd>{label('encoder', route.encoder)}</dd></div>
  </dl>
  {#if route.window}
    <p>Only Windows Graphics Capture (WGC) can capture a single window.</p>
  {/if}
  {#if route.missing}
    <div class="warning">
      <strong>Saved graphics card not found.</strong>
      <Button onclick={onautomatic}>Use automatic GPU selection</Button>
    </div>
  {/if}
</div>

<style>
  .preview { container-type: inline-size; padding: var(--space-4) var(--inset); font-size: var(--text-sm); overflow-wrap: anywhere; }
  dl { display: grid; grid-template-columns: minmax(0, 1fr); gap: var(--space-3); }
  @container (min-width: 18rem) {
    dl { grid-template-columns: repeat(2, minmax(0, 1fr)); }
  }
  @container (min-width: 42rem) {
    dl { grid-template-columns: repeat(4, minmax(0, 1fr)); }
  }
  dt { color: var(--muted); }
  dd { margin: 0; font-weight: var(--weight-semibold); }
  dl, p, .warning { margin: var(--space-2) 0 0; }
  .warning { display: flex; flex-wrap: wrap; align-items: center; gap: var(--space-3); }
</style>
