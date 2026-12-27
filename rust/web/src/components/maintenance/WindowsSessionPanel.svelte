<script lang="ts">
  import FailureText from '../FailureText.svelte';
  import { onMount } from 'svelte';
  import Button from '../Button.svelte';
  import { api, type ConsoleRecovery } from '../../lib/api';
  import { confirm, failed, notify } from '../../lib/feedback.svelte';
  import Topic from './Topic.svelte';
  import { reason } from './util';

  let recovery = $state<ConsoleRecovery | null>(null);
  /** Checking the status and returning the desktop are separate: only the one running spins. */
  let checking = $state(false);
  let returning = $state(false);
  let error = $state('');
  let requested = $state(false);

  async function refresh() {
    if (checking) return;
    checking = true;
    try {
      recovery = (await api.sessions.console()).recovery;
      error = '';
    } catch (cause) {
      error = reason(cause);
      recovery = null;
    } finally {
      checking = false;
    }
  }

  async function returnToConsole() {
    const selected = recovery;
    if (!selected?.can_reattach || checking || returning) return;
    const ok = await confirm({
      title: 'Return the desktop to the PC’s screen?',
      message: 'Your desktop shows on the PC’s own screen, where anyone at the PC can see it, and Remote Desktop disconnects. Stop every stream first.',
      confirm: 'Return to console',
    });
    if (!ok) return;
    returning = true;
    try {
      await api.sessions.returnToConsole(selected);
      requested = true;
      recovery = null;
      notify('Windows was asked to return the desktop to the console.', 'ok');
    } catch (cause) {
      failed('Returning to the console failed', cause);
    } finally {
      returning = false;
    }
  }

  onMount(refresh);
</script>

<Topic
  id="windows-session"
  title="Windows session"
  text={recovery
    ? recovery.reason
    : checking
      ? 'Checking the Windows session…'
      : ''}
  live
>
  {#snippet actions()}
    <!-- Offered only when Windows allows it; the reason beside it says why not. -->
    {#if recovery?.can_reattach}
      <Button variant="primary" busy={returning} disabled={checking} onclick={returnToConsole}>Return to console</Button>
    {/if}
    <Button icon="refresh" busy={checking} disabled={returning} onclick={refresh}>
      Check again<span class="visually-hidden">: Windows session</span>
    </Button>
  {/snippet}
  {#if error}
    <div class="notice danger" role="alert"><FailureText title="Could not check the Windows session." detail={error} /></div>
  {/if}
  {#if requested}
    <p class="notice" role="status">Return requested. Windows may restart Rubylight while it switches sessions.</p>
  {/if}
</Topic>
