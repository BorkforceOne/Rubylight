<script lang="ts">
  import { macHost, posixHost } from '../../lib/platform';
  import { onDestroy } from 'svelte';
  import Button from '../Button.svelte';
  import { api } from '../../lib/api';
  import { confirm, failed } from '../../lib/feedback.svelte';
  import { backAfterRestart, confirmRestart } from './host';
  import RestartDelay from './RestartDelay.svelte';
  import Topic from './Topic.svelte';

  let phase = $state<'running' | 'restarting' | 'late' | 'stopped'>('running');
  let action = $state<'restart' | 'quit' | null>(null);
  const states = {
    running: { status: 'ready', label: 'Running' },
    restarting: { status: 'busy', label: 'Restarting' },
    late: { status: 'warning', label: 'Not responding' },
    stopped: { status: 'error', label: 'Stopped' },
  } as const;
  let alive = true;
  onDestroy(() => (alive = false));

  async function restart() {
    if (action || phase === 'stopped') return;
    const ok = await confirmRestart();
    if (!ok || action) return;
    const previous = phase;
    action = 'restart';
    phase = 'restarting';
    try {
      await api.host.restart();
    } catch (error) {
      phase = previous;
      action = null;
      failed('Restart failed', error);
      return;
    }
    const back = await backAfterRestart(() => alive);
    action = null;
    if (back) {
      phase = 'running';
    } else if (alive) {
      phase = 'late';
    }
  }

  async function quit() {
    if (action || phase === 'stopped') return;
    const ok = await confirm({
      title: 'Quit Rubylight?',
      message: posixHost
        ? 'Streaming stops and this console goes offline. Start Rubylight again to reconnect.'
        : 'Streaming stops and this console goes offline.\n\nWhen Rubylight runs as a service, Windows restarts it after a crash but not after Quit. It stays stopped until you start the service again or restart the PC.',
      confirm: 'Quit',
      danger: true,
    });
    if (!ok || action) return;
    action = 'quit';
    try {
      await api.host.quit();
      phase = 'stopped';
    } catch (error) {
      failed('Quit failed', error);
    } finally {
      action = null;
    }
  }
</script>

<Topic
  id="host"
  title="Rubylight"
  level={2}
  state={states[phase]}
  text="Restart ends streams and applies settings that need it. Quit stops Rubylight until it is started again."
>
  {#snippet actions()}
    {#if phase !== 'late'}
      <Button icon="refresh" busy={action === 'restart'} disabled={phase === 'stopped' || action !== null} onclick={restart}>Restart</Button>
      <Button variant="danger" icon="power" busy={action === 'quit'} disabled={phase === 'stopped' || action !== null} onclick={quit}>Quit</Button>
    {/if}
  {/snippet}
  {#if macHost}
    <p class="notice">Before streaming away from home, check Screen Recording on your Mac. macOS may ask you to allow it again. Choose Review permissions in the Rubylight menu.</p>
  {/if}
  {#if phase === 'restarting'}
    <p class="notice" role="status">Restarting. This console reconnects when Rubylight is back.</p>
  {:else if phase === 'late'}
    <RestartDelay onready={() => (phase = 'running')} />
  {:else if phase === 'stopped'}
    <p class="notice danger" role="status">Rubylight has stopped. This console is offline until Rubylight starts again.</p>
  {/if}
</Topic>
