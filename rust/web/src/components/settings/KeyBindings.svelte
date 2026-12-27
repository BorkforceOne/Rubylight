<script lang="ts">
  import { tick } from 'svelte';
  import type { ConfigValue } from '../../lib/api';
  import Button from '../Button.svelte';
  import RemoveButton from '../RemoveButton.svelte';
  import { keyName, keyNames, readKeyPairs } from './keybindings';

  let { id, value, onchange, describedby }: {
    id: string;
    value: ConfigValue;
    onchange: (value: ConfigValue) => void;
    describedby?: string;
  } = $props();

  const pairs = $derived(readKeyPairs(value));
  let from = $state<number | undefined>();
  let to = $state<number | undefined>();
  let first = $state<HTMLSelectElement>();
  const replacing = $derived(pairs?.some(([source]) => source === from));

  async function apply() {
    if (!pairs || from === undefined || to === undefined) return;
    const next = new Map(pairs);
    next.set(from, to);
    onchange([...next].flat());
    from = to = undefined;
    await tick();
    first?.focus();
  }

  function remove(key: number) {
    if (!pairs) return;
    onchange(pairs.filter(([source]) => source !== key).flat());
    if (from === key) from = to = undefined;
    void tick().then(() => first?.focus());
  }
</script>

{#snippet options(selected?: number)}
  <option value={undefined}>Choose a key</option>
  {#if selected !== undefined && !keyNames.has(selected)}
    <option value={selected}>{keyName(selected)}</option>
  {/if}
  {#each keyNames as [code, name] (code)}
    <option value={code}>{name}</option>
  {/each}
{/snippet}

{#if pairs === null}
  <p role="alert">This key map could not be read.</p>
  <div><Button onclick={() => onchange([])}>Start over</Button></div>
{:else}
  {#each pairs as [source, replacement] (source)}
    <div class="binding">
      <span><kbd>{keyName(source)}</kbd> → <kbd>{keyName(replacement)}</kbd></span>
      <Button size="sm" onclick={() => {
        from = source;
        to = replacement;
        first?.focus();
      }}>Edit<span class="visually-hidden"> {keyName(source)}</span></Button>
      <RemoveButton label="Remove {keyName(source)}" onclick={() => remove(source)} />
    </div>
  {/each}
  <div class="new-binding">
    <label>From
      <select class="select" {id} aria-describedby={describedby} bind:this={first} bind:value={from}>
        {@render options(from)}
      </select>
    </label>
    <label>To
      <select class="select" bind:value={to}>
        {@render options(to)}
      </select>
    </label>
    <Button icon={replacing ? 'check' : 'plus'} disabled={from === undefined || to === undefined} onclick={apply}>
      {replacing ? 'Replace mapping' : 'Add mapping'}
    </Button>
  </div>
{/if}

<style>
  .binding, .new-binding {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    flex-wrap: wrap;
  }
  .binding > span { flex: 1 1 auto; overflow-wrap: anywhere; }
  .new-binding { align-items: end; }
  label {
    display: grid;
    gap: var(--space-1);
    flex: 1 1 9rem;
    min-width: 0;
    color: var(--ink-2);
    font-size: var(--text-sm);
  }
  select { min-width: 0; }
</style>
