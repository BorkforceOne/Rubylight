<script lang="ts">
  import { api } from '../../lib/api';
  import Button from '../Button.svelte';

  let busy = $state(false);
  let result = $state<Awaited<ReturnType<typeof api.config.testMicrophone>>>();
  let error = $state('');

  async function check() {
    busy = true;
    error = '';
    result = undefined;
    try {
      result = await api.config.testMicrophone();
      error = result.error ?? '';
    } catch (e) {
      error = String(e);
    } finally {
      busy = false;
    }
  }
</script>

<Button size="sm" {busy} onclick={check}>Test microphone</Button>
<div role="status">
  {#if result?.endpoint}
    <p>{result.endpoint} · {result.format ?? 'Unavailable'}</p>
  {/if}
  {#if result && result.peak_db !== null}
    <p>Signal received</p>
    <p>{result.peak_db.toFixed(1)} dBFS · {result.delay_ms === null ? 'Unavailable' : result.delay_ms + ' ms'}</p>
    {#if result.clipped}<p>Clipping. Lower the recording level and test again.</p>{/if}
  {/if}
  {#if error}<p>{error}</p>{/if}
</div>
