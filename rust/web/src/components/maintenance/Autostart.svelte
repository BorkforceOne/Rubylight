<script lang="ts">
  import { onMount } from 'svelte';
  import { api } from '../../lib/api';
  import { linuxHost } from '../../lib/platform';
  import { failed } from '../../lib/feedback.svelte';
  import Toggle from '../Toggle.svelte';

  let enabled = $state<boolean | null>(null);
  let saving = $state(false);
  onMount(() => {
    void api.host.autostart().then(state => { enabled = state.enabled; }).catch(() => {});
  });

  async function change() {
    if (enabled === null || saving) return;
    saving = true;
    const before = enabled;
    enabled = !before;
    try {
      enabled = (await api.host.setAutostart(enabled)).enabled;
    } catch (error) {
      enabled = before;
      failed('Could not change automatic startup', error);
    } finally {
      saving = false;
    }
  }
</script>

{#if enabled !== null}
  <Toggle label={linuxHost ? 'Start Rubylight when I sign in' : 'Start Rubylight with Windows'}
    hint="If you turn this off, you can’t connect after a restart until you open Rubylight on this PC."
    checked={enabled} disabled={saving} onchange={change} />
{/if}
