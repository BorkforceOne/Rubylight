<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { api, ApiError, type PrivateNetworks } from '../../lib/api';
  import { hostText } from '../../lib/i18n';
  import { poll } from '../../lib/format';
  import { keepRowFocus, returnFocus } from '../../lib/design/focus';
  import Panel from '../Panel.svelte';
  import { removeNetwork, compactId, networkLimit, networkRequest, type NetworkProfile } from './private-networks';
  import { reason } from './util';

  let { initial, configured, awaitsRestart, saving, onenable, onrestart }: {
    initial?: PrivateNetworks;
    configured: boolean;
    awaitsRestart: boolean;
    saving: boolean;
    onenable: () => void;
    onrestart: () => void;
  } = $props();

  // Undefined until the first read, null when this browser cannot manage networks.
  let snapshot = $state<PrivateNetworks | null | undefined>(untrack(() => initial));
  let localOnly = $state(false);
  let ready = $derived(configured && snapshot?.enabled && !awaitsRestart);
  let supported = $derived(snapshot?.tailscale || snapshot?.zerotier);
  let visible = $derived(supported || snapshot?.profiles.length || snapshot?.error);
  let provider = $state(untrack(() => initial?.tailscale === false ? 'zerotier' : 'tailscale'));
  let advanced = $state(false);
  let idField = $state<HTMLInputElement>();
  let network = $state('');
  let acceptRoutes = $state(false);
  let limit = $derived(networkLimit(snapshot?.profiles ?? [], provider, network));
  let request = $derived(networkRequest(provider, network, acceptRoutes));
  let busy = $state(false);
  let problem = $state('');
  let refreshProblem = $state('');
  let sequence = 0;
  let alive = true;
  onDestroy(() => (alive = false));

  async function refresh() {
    if (busy) return;
    const current = ++sequence;
    try {
      const result = await api.health.networks();
      if (current !== sequence) return;
      if (result.tailscale && !result.zerotier) selectProvider('tailscale');
      if (result.zerotier && !result.tailscale) selectProvider('zerotier');
      snapshot = result;
      localOnly = false;
      refreshProblem = '';
    } catch (error) {
      if (current !== sequence) return;
      if (error instanceof ApiError && error.status === 403) {
        snapshot = null;
        localOnly = true;
      } else if (error instanceof ApiError && error.status === 401) {
        snapshot = null;
        localOnly = false;
      } else {
        refreshProblem = hostText(reason(error));
      }
    }
  }

  async function mutate(task: () => Promise<PrivateNetworks>, resetForm: boolean) {
    if (busy || !alive) return;
    busy = true;
    ++sequence;
    problem = '';
    try {
      const next = await task();
      if (!alive) return;
      snapshot = next;
      refreshProblem = '';
      if (resetForm) {
        network = '';
        acceptRoutes = false;
        advanced = false;
      }
    } catch (error) {
      if (!alive) return;
      problem = hostText(reason(error));
    } finally {
      if (alive) busy = false;
    }
  }

  function selectProvider(next: string) {
    if (provider === next) return;
    provider = next;
    network = '';
    acceptRoutes = false;
    advanced = false;
    problem = '';
  }

  async function add() {
    const body = request;
    if (!ready || limit || !body) return;
    await mutate(() => api.health.changeNetwork(body), true);
  }

  async function remove(profile: NetworkProfile) {
    if (busy) return;
    await removeNetwork(profile, (task) => mutate(task, false));
  }

  async function signIn(id: string) {
    if (busy) return;
    busy = true;
    ++sequence;
    problem = '';
    const opened = window.open('', '_blank');
    try {
      snapshot = await api.health.changeNetwork({login: id});
      refreshProblem = '';
      const link = snapshot.profiles.find((profile) => profile.id === id)?.detail ?? '';
      if (link.startsWith('https://')) {
        if (opened) {
          opened.opener = null;
          opened.location.replace(link);
        } else {
          window.location.assign(link);
        }
      } else {
        opened?.close();
        problem = 'Could not open the link';
      }
    } catch (error) {
      opened?.close();
      problem = hostText(reason(error));
    } finally {
      busy = false;
    }
  }

  onMount(() => poll(() => {
    if (snapshot === undefined || visible) return refresh();
  }, 2000));
</script>

{#if snapshot && visible}
  <Panel title="Private networks" level={3}
    description="In Nightjar, add the PC by its Tailscale name or IP address.">
    <div class="stack" {@attach keepRowFocus}>
      {#if snapshot.error}<p role="alert">{hostText(snapshot.error)}</p>{/if}
      <p class="muted">Up to eight networks can run together. ZeroTier networks share a node. Removing a network disconnects its streams.</p>
      {#each snapshot.profiles as profile (profile.id)}
        <div class="membership">
          <strong>{profile.provider === 'tailscale' ? 'Tailscale' : 'ZeroTier'}</strong>
          <span>{profile.network}</span>
          {#if profile.provider === 'zerotier'}
            <label><input type="checkbox" disabled={busy} checked={!!profile.acceptRoutes}
              onchange={(event) => {
                const acceptRoutes = event.currentTarget.checked;
                event.currentTarget.checked = !!profile.acceptRoutes;
                void mutate(() => api.health.changeNetwork({routes: profile.id, acceptRoutes}), false);
              }} />Accept subnet routes on this network</label>
          {:else if profile.acceptRoutes}
            <span>Accept subnet routes on this network</span>
          {/if}
          {#if profile.state === 'login'}
            {#if profile.detail.startsWith('https://') || profile.again}
              <button type="button" disabled={busy} onclick={() => signIn(profile.id)}>
                {profile.again ? 'Sign in again' : 'Sign in to Tailscale'}
              </button>
            {:else}
              <span>Connecting…</span>
            {/if}
          {:else if profile.state === 'approve'}
            <span>Approve this device in your network. {profile.detail}</span>
          {:else if profile.state === 'online'}
            <span>Connected · {profile.detail}</span>
          {:else if profile.state === 'error'}
            <span>{hostText(profile.detail)}</span>
          {:else}
            <span>{profile.detail || 'Connecting…'}</span>
          {/if}
          <button type="button" disabled={busy} onclick={() => remove(profile)}>Remove</button>
        </div>
      {/each}
      {#if supported && !ready}
        {#if configured}
          <p role="status">Restart required</p>
          <button type="button" use:returnFocus disabled={saving || busy} onclick={onrestart}>Restart Rubylight</button>
        {:else}
          <p role="status">Play over the internet is off</p>
          <button type="button" use:returnFocus disabled={saving || busy} onclick={onenable}>Turn on Play over the internet</button>
        {/if}
      {:else if supported}
        <label>Network
          <select value={provider} disabled={busy} onchange={async (event) => {
            selectProvider(event.currentTarget.value);
            await tick();
            if (!limit) idField?.focus();
          }}>
            {#if snapshot.tailscale}<option value="tailscale">Tailscale</option>{/if}
            {#if snapshot.zerotier}<option value="zerotier">ZeroTier</option>{/if}
          </select>
        </label>
        {#if provider === 'zerotier'}
          <label>Network ID (16 hex digits)
            <input bind:this={idField} value={network} disabled={busy} spellcheck="false" autocomplete="off"
              aria-invalid={!!network && !request} aria-describedby={network && !request && !limit ? 'network-hint' : undefined}
              oninput={(event) => {
                const input = event.currentTarget;
                network = compactId(input.value);
                if (input.value !== network) input.value = network;
              }} />
          </label>
          {#if network && !request && !limit}
            <span id="network-hint">Enter a managed 16-digit ZeroTier network ID</span>
          {/if}
        {/if}
        <details bind:open={advanced}>
          <summary>Advanced</summary>
          {#if provider === 'tailscale'}
            <label>Coordination server URL (optional)
              <input bind:value={network} disabled={busy} spellcheck="false" autocomplete="off" maxlength={256} />
            </label>
          {/if}
          <label><input type="checkbox" disabled={busy} bind:checked={acceptRoutes} />
            Accept subnet routes on this network
          </label>
        </details>
        {#if limit}<p role="status">{hostText(limit)}</p>{/if}
        <button type="button" disabled={busy || !!limit || !request} onclick={add}>Add network</button>
      {/if}
      {#if problem || refreshProblem}<p role="alert">{problem || refreshProblem}</p>{/if}
    </div>
  </Panel>
{:else if localOnly}
  <Panel title="Private networks" level={3}>
    <p class="muted">Manage private networks in the console opened on the PC itself.</p>
  </Panel>
{/if}

<style>
  summary { cursor: pointer; padding-block: .75rem; }
  details label { margin-top: .75rem; }
  .stack, label { display: grid; gap: .6rem; }
  .stack { gap: 1rem; }
  .membership, label:has(input[type='checkbox']) { display: flex; flex-wrap: wrap; align-items: center; gap: .75rem; }
  .membership span { overflow-wrap: anywhere; }
  button { justify-self: start; }
</style>
