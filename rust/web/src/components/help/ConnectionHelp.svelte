<script lang="ts">
  // Help's connection facts: what a streaming app lists this PC as, and the address to add it by.
  import Button from '../Button.svelte';
  import HostAddress from '../HostAddress.svelte';
  import Panel from '../Panel.svelte';
  import type { Metadata } from '../../lib/api';

  let { metadata }: { metadata: Metadata | null } = $props();

  const others = $derived(metadata ? (metadata.pc_addresses ?? []).filter((address) => address !== metadata.pc_address) : []);
  const paired = $derived(metadata?.paired_devices ?? null);
</script>

<Panel id="connect" title="Connect a device" description="If your device doesn’t list this PC, add it there by this address. Both must be on the same network.">
  {#snippet actions()}
    <Button href="/devices?pair=qr" icon="link" size="sm" variant={paired === 0 ? 'primary' : 'secondary'}>Pair a device</Button>
  {/snippet}
  {#if metadata}
    <dl class="facts">
      <dt>Listed as</dt>
      <dd><strong>{metadata.host_name}</strong></dd>
      <dt>Address</dt>
      <dd><HostAddress address={metadata.pc_address} /></dd>
      {#if others.length}
        <dt>Other networks</dt>
        <dd>
          {#each others as address (address)}<div><HostAddress {address} /></div>{/each}
        </dd>
      {/if}
      <dt>Paired devices</dt>
      <dd>{paired === 0 ? 'None yet' : paired}</dd>
    </dl>
  {:else}
    <p class="muted loading" aria-busy="true">Loading this PC’s address…</p>
  {/if}
</Panel>

<style>
  .facts {
    align-items: center;
  }
  /* A phone keeps an address whole beside the longest label. */
  @media (max-width: 480px) {
    .facts {
      grid-template-columns: fit-content(38%) minmax(0, 1fr);
      column-gap: var(--space-3);
    }
  }
  strong {
    font-weight: var(--weight-semibold);
  }
  .loading {
    font-size: var(--text-sm);
  }
</style>
