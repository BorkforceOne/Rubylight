<script lang="ts">
  // The host may already have restarted. Recheck connectivity without repeating the command.
  import { onDestroy } from 'svelte';
  import { errorMessage } from '../../lib/errors';
  import { refreshMetadata } from '../../lib/session.svelte';
  import Banner from '../Banner.svelte';
  import Button from '../Button.svelte';
  import FailureText from '../FailureText.svelte';
  import { RESTART_DELAY } from './host';

  let { onready, ondismiss }: { onready: () => void; ondismiss?: () => void } = $props();
  let checking = $state(false);
  let detail = $state('');
  let alive = true;
  onDestroy(() => (alive = false));

  async function check() {
    if (checking) return;
    checking = true;
    try {
      await refreshMetadata();
    } catch (error) {
      detail = errorMessage(error);
      return;
    } finally {
      checking = false;
    }
    if (alive) onready();
  }
</script>

<Banner tone="warn" live {ondismiss}>
  <FailureText title={RESTART_DELAY} {detail} />
  {#snippet actions()}
    <Button icon="refresh" busy={checking} onclick={check}>Check again</Button>
  {/snippet}
</Banner>
