<script lang="ts">
  import type { Config, Metadata } from '../../lib/api';
  import { audioRoute } from './routing';

  let { values, metadata }: { values: Config; metadata?: Metadata | null } = $props();
  const route = $derived(audioRoute(values, metadata));
</script>

<div aria-live="polite" class="routing">
  {#if values.audio_capture_mode === 'display'}
    <p>Display app leaves PC playback unchanged.</p>
  {:else}
    {#if values.audio_capture_mode === 'system'}
      <p><strong>Preview</strong> · {values.play_audio_on_pc ? route.pc : route.quiet}</p>
    {/if}
    {#if route.explicit}
      <p>PC playback requests bypass the virtual device. Background streams use it even when PC playback is requested.</p>
    {:else if !values.play_audio_on_pc}
      <p>A client can still request local PC audio even when this is off. Background streams never play audio on the PC.</p>
    {/if}
  {/if}
</div>

<style>
  .routing { padding: 0 var(--inset) var(--space-4); font-size: var(--text-sm); overflow-wrap: anywhere; }
  p { margin: 0; }
  p + p { margin-top: var(--space-1); color: var(--muted); }
</style>
