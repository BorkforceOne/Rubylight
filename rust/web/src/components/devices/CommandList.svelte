<script lang="ts">
  import { windowsHost } from '../../lib/platform';
  import { lower } from '../../lib/i18n';
  import Button from '../Button.svelte';
  import RemoveButton from '../RemoveButton.svelte';
  import { commandRow, type CommandRow } from './device';

  let { rows = $bindable(), label, hint }: { rows: CommandRow[]; label: string; hint: string } = $props();

  // The host refuses longer lists.
  const LIMIT = 64;
</script>

<fieldset class="commands">
  <legend>{label}</legend>
  <p class="hint">{hint}</p>
  {#each rows as row, index (row.key)}
    <div class="command">
      <input
        class="input mono"
        aria-label="{label}, command {index + 1}"
        autocomplete="off"
        spellcheck="false"
        bind:value={row.cmd}
      />
      {#if windowsHost || row.elevated}
        <label class="command-check">
          <input type="checkbox" bind:checked={row.elevated} />
          As administrator
        </label>
      {/if}
      <RemoveButton compact label="Remove {lower(label)} command {index + 1}" onclick={() => rows.splice(index, 1)} />
    </div>
  {:else}
    <p class="muted none">No commands.</p>
  {/each}
  <div>
    <Button size="sm" icon="plus" disabled={rows.length >= LIMIT} onclick={() => rows.push(commandRow())}>
      Add command
    </Button>
  </div>
</fieldset>

<style>
  .commands {
    display: grid;
    gap: var(--space-2);
    margin: 0;
    padding: 0;
    border: 0;
    min-width: 0;
  }
  legend {
    padding: 0;
    font-weight: var(--weight-medium);
    font-size: var(--text-sm);
  }
  .hint,
  .none {
    font-size: var(--text-xs);
    color: var(--muted);
  }
  .command {
    display: grid;
    grid-template-columns: minmax(0, 1fr) auto auto;
    align-items: center;
    gap: var(--space-2) var(--space-3);
  }
  @media (max-width: 520px) {
    .command {
      grid-template-columns: minmax(0, 1fr) auto;
      padding-bottom: var(--space-2);
      border-bottom: 1px solid var(--line);
    }
    .command .input {
      grid-column: 1 / -1;
    }
  }
</style>
