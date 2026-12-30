<script lang="ts">
  import { macHost, MAC_UNAVAILABLE } from '../../lib/platform';
  import { PERMISSION_GROUPS, type Draft } from './device';

  let {
    draft = $bindable(),
    sleepUnavailable = null,
    hibernateUnavailable = null,
  }: {
    draft: Draft;
    sleepUnavailable?: string | null;
    hibernateUnavailable?: string | null;
  } = $props();

  function setPermission(bit: number, granted: boolean) {
    draft.perm = granted ? draft.perm | bit : draft.perm & ~bit;
  }
</script>

<div class="permissions"><div class="groups">
  {#each PERMISSION_GROUPS as group (group.name)}
    <fieldset>
      <legend>{group.name}</legend>
      {#each group.items as item (item.bit)}
        <label class="check">
          <input
            type="checkbox"
            checked={(draft.perm & item.bit) === item.bit}
            onchange={(event) => setPermission(item.bit, event.currentTarget.checked)}
          />
          {item.label}{#if item.detail}: {item.detail}{/if}
        </label>
      {/each}
      {#if group.name === 'Other'}
        <!-- Not a permission bit: the host keeps it as its own setting for this device. -->
        <label class="check">
          <input type="checkbox" bind:checked={draft.host_control} />
          Host control: change graphics driver settings, quit games, install a Rubylight update and manage guests from this device
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={draft.pairing_approve} />
          Approve new devices: pair another device from this device
        </label>
        {#if macHost}
          <p class="note">{MAC_UNAVAILABLE.power}</p>
          <p class="note">{MAC_UNAVAILABLE.usb}</p>
        {:else}
        {#if sleepUnavailable && hibernateUnavailable}
          <p class="note">Sleep PC is unavailable: {sleepUnavailable}. Hibernate PC is unavailable: {hibernateUnavailable}.</p>
        {:else}
          <label class="check">
            <input type="checkbox" bind:checked={draft.allow_sleep} />
            {#if !sleepUnavailable && !hibernateUnavailable}
              Sleep and hibernate PC: put this PC to sleep or hibernate it from this device while nothing is running
            {:else if !sleepUnavailable}
              Sleep PC: put this PC to sleep from this device while nothing is running
            {:else}
              Hibernate PC: hibernate this PC from this device while nothing is running
            {/if}
          </label>
          {#if sleepUnavailable}
            <p class="note">Sleep PC is unavailable: {sleepUnavailable}.</p>
          {/if}
        {/if}
        <label class="check">
          <input type="checkbox" bind:checked={draft.allow_restart_shutdown} />
          Restart and shut down PC: from this device while nothing is running
        </label>
        <label class="check">
          <input type="checkbox" bind:checked={draft.allow_usb} />
          USB devices: attach USB devices plugged into this device to this PC during a stream, while USB forwarding is on in Settings
        </label>
        {/if}
      {/if}
    </fieldset>
  {/each}
</div></div>

<style>
  .permissions {
    container-type: inline-size;
  }
  .note {
    font-size: var(--text-xs);
    color: var(--muted);
    line-height: 1.45;
  }
  .groups {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--space-4) var(--space-5);
    margin-block-start: var(--space-3);
  }
  /* The last group has the sentences, so it gets the room. */
  @container (min-width: 440px) {
    .groups {
      grid-template-columns: repeat(2, minmax(0, 1fr));
    }
    fieldset:last-child {
      grid-column: 1 / -1;
    }
  }
  @container (min-width: 640px) {
    .groups {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr) minmax(0, 2fr);
    }
    fieldset:last-child {
      grid-column: auto;
    }
  }
  /* A named group of ticks, not another box inside the device's row. */
  fieldset {
    display: grid;
    align-content: start;
    margin: 0;
    padding: 0;
    border: 0;
    min-width: 0;
  }
  legend {
    padding: 0 0 var(--space-1);
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    color: var(--muted);
  }
  /* Each line is a full target; the box stays with the first line of a long one. */
  .check {
    display: flex;
    align-items: flex-start;
    gap: var(--space-3);
    min-height: var(--control-height);
    padding-block: calc((var(--control-height) - 1lh) / 2);
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
    cursor: pointer;
  }
</style>
