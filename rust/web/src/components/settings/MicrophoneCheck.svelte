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
  {#if result && result.peak_db !== null}
    <p>The virtual microphone received the test signal.</p>
    <p>Level {result.peak_db.toFixed(1)} dBFS</p>
    {#if result.delay_ms === null}
      <p>Delay couldn't be measured.</p>
    {:else}
      <p>Delay {result.delay_ms} ms</p>
    {/if}
    {#if result.clipped}<p>Clipping. Lower the recording level and test again.</p>{/if}
    {#if result.endpoint}<p>Choose {result.endpoint} in your game or voice app.</p>{/if}
  {:else if result?.endpoint}
    <p>{result.endpoint}</p>
  {/if}
  {#if result?.format}<p>{result.format}</p>{/if}
  {#if error}<p>{error}</p>{/if}
</div>
