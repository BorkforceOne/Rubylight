<script lang="ts">
  import FailureText from '../FailureText.svelte';
  // The monitor an app streams: one of this PC's, as Settings lists them, or a name typed for one that is not connected.
  import { linuxHost } from '../../lib/platform';
  import { onMount } from 'svelte';
  import Field from '../Field.svelte';
  import { refreshMetadata, session } from '../../lib/session.svelte';
  import type { AppDraft } from './draft.svelte';

  let { draft }: { draft: AppDraft } = $props();

  const KEY = 'display-output';
  /** No monitor has this name: the choice that opens the text field. */
  const TYPED = '\u0000typed';

  const id = $props.id();
  const saved = $derived(draft.text(KEY));
  const status = $derived(session.metadata?.capture_status);
  const same = (a: string, b: string) => a.toLowerCase() === b.trim().toLowerCase();

  const monitors = $derived.by(() => {
    const options: { value: string; label: string }[] = [];
    for (const display of status?.displays ?? []) {
      const name = display.display_name;
      if (!name) continue;
      // The host also matches the device id; keep the stored spelling selected.
      const value = [name, display.device_id].some((field) => field && same(field, saved)) ? saved : name;
      if (options.some((option) => option.value === value)) continue;
      const label = display.friendly_name || `Display ${options.length + 1}`;
      options.push({ value, label: display.primary ? `${label} · primary` : label });
    }
    return options;
  });
  const listed = $derived(monitors.some((option) => option.value === saved));

  /** Stays on while the field is edited, also when it is empty or holds a listed name on the way. */
  let typing = $state(false);
  const typed = $derived(typing || (saved !== '' && !listed));

  function choose(value: string) {
    typing = value === TYPED;
    if (!typing) draft.setText(KEY, value);
  }

  // A monitor may have been connected since the console opened. The known list stays if this fails.
  onMount(() => void refreshMetadata().catch(() => {}));
</script>

<Field
  label="Physical display"
  {id}
  hint="A monitor chosen here is streamed in place of a virtual display, unless the device asks for one."
>
  <select {id} class="select" aria-describedby="{id}-hint" bind:value={() => (typed ? TYPED : saved), choose}>
    <option value="">Use default</option>
    {#each monitors as option (option.value)}
      <option value={option.value}>{option.label}</option>
    {/each}
    <option value={TYPED}>Another monitor</option>
    {#if session.metadata === null}
      <option disabled value={'\u0000loading'}>Loading…</option>
    {/if}
  </select>
</Field>
{#if status?.error}<FailureText title="Could not list displays." detail={status.error} />{/if}
{#if typed}
  <Field
    label="Monitor name"
    id="{id}-name"
    hint={linuxHost ? 'Output name, such as DP-1. Leave blank to use the device or host setting.' : 'Windows’ name of the monitor to stream, such as \\\\.\\DISPLAY1. Leave empty to use the device or host setting.'}
  >
    <input
      id="{id}-name"
      class="input mono"
      autocomplete="off"
      spellcheck="false"
      aria-describedby="{id}-name-hint"
      bind:value={() => saved, (value) => { typing = true; draft.setText(KEY, value); }}
    />
  </Field>
{/if}
