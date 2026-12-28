<script lang="ts">
  import { onMount } from 'svelte';
  import { api, type PrivateNetworks } from '../../lib/api';
  import Panel from '../Panel.svelte';
  import { reason } from './util';

  let snapshot = $state<PrivateNetworks>();
  let provider = $state('tailscale');
  let network = $state('');
  let acceptRoutes = $state(false);
  let busy = $state(false);
  let problem = $state('');
  let sequence = 0;

  async function refresh() {
    const current = ++sequence;
    try {
      const result = await api.health.networks();
      if (current !== sequence) return;
      if (!snapshot && !result.tailscale) provider = 'zerotier';
      snapshot = result;
    } catch (error) {
      if (snapshot && current === sequence) problem = reason(error);
    }
  }

  async function change(remove?: string) {
    if (busy) return;
    busy = true;
    ++sequence;
    problem = '';
    try {
      snapshot = await api.health.changeNetwork(remove ? {remove} : {provider, network, acceptRoutes});
      network = '';
      acceptRoutes = false;
    } catch (error) {
      problem = reason(error);
    } finally {
      busy = false;
    }
  }

  onMount(() => {
    void refresh();
    const timer = setInterval(() => {
      if (!busy && snapshot?.profiles.some((p) => !['online', 'error'].includes(p.state))) void refresh();
    }, 2000);
    return () => clearInterval(timer);
  });
</script>

{#if snapshot && (snapshot.tailscale || snapshot.zerotier || snapshot.profiles.length)}
  <Panel title="Private networks" level={3}
    description="Join the same network in Nightjar. After both devices join, restart Nightjar and connect at home so it learns this PC’s address.">
    <div class="stack">
      <p class="muted">One ZeroTier network can be active alongside Tailscale. Removing a network disconnects its streams and deletes this app’s local network identity.</p>
      {#each snapshot.profiles as profile (profile.id)}
        <div class="membership">
          <strong>{profile.provider === 'tailscale' ? 'Tailscale' : 'ZeroTier'}</strong>
          <span>{profile.network}</span>
          {#if profile.state === 'login' && profile.detail.startsWith('https://')}
            <a href={profile.detail} target="_blank" rel="noopener noreferrer">Sign in to Tailscale</a>
          {:else if profile.state === 'approve'}
            <span>Approve this device in your network. {profile.detail}</span>
          {:else if profile.state === 'online'}
            <span>Connected · {profile.detail}</span>
          {:else}
            <span>{profile.detail || 'Connecting…'}</span>
          {/if}
          <button type="button" disabled={busy} onclick={() => change(profile.id)}>Remove</button>
        </div>
      {/each}
      {#if !snapshot.enabled}
        <p>Turn on Play over the internet and save before adding a network.</p>
        <button type="button" onclick={refresh}>Refresh</button>
      {:else}
        <label>Network
          <select bind:value={provider} onchange={() => { network = ''; acceptRoutes = false; }}>
            {#if snapshot.tailscale}<option value="tailscale">Tailscale</option>{/if}
            {#if snapshot.zerotier}<option value="zerotier">ZeroTier</option>{/if}
          </select>
        </label>
        <label>{provider === 'zerotier' ? 'Network ID' : 'Coordination server URL (optional)'}
          <input bind:value={network} spellcheck="false" autocomplete="off"
            maxlength={provider === 'zerotier' ? 16 : 256} />
        </label>
        <label><input type="checkbox" bind:checked={acceptRoutes} /> Accept subnet routes on this network</label>
        <button type="button" disabled={busy || (provider === 'zerotier' && !network)} onclick={() => change()}>Add network</button>
      {/if}
      {#if problem}<p role="alert">{problem}</p>{/if}
    </div>
  </Panel>
{/if}

<style>
  .stack, label { display: grid; gap: .6rem; }
  .stack { gap: 1rem; }
  .membership, label:has(input[type='checkbox']) { display: flex; flex-wrap: wrap; align-items: center; gap: .75rem; }
  .membership span { overflow-wrap: anywhere; }
  button { justify-self: start; }
</style>
