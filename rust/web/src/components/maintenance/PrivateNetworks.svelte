<script lang="ts">
  import { onDestroy, onMount, tick, untrack } from 'svelte';
  import { api, ApiError, type PrivateNetworks } from '../../lib/api';
  import { hostText } from '../../lib/i18n';
  import { poll } from '../../lib/format';
  import { keepRowFocus, returnFocus } from '../../lib/design/focus';
  import Button from '../Button.svelte';
  import Disclosure from '../Disclosure.svelte';
  import Field from '../Field.svelte';
  import Panel from '../Panel.svelte';
  import StatusPill from '../StatusPill.svelte';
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

  const canSignIn = (profile: NetworkProfile) => profile.detail.startsWith('https://') || profile.again;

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
      {#if snapshot.error}<p class="notice danger" role="alert">{hostText(snapshot.error)}</p>{/if}
      <p class="muted">Up to eight networks can run together. ZeroTier networks share a node. Removing a network disconnects its streams.</p>
      {#each snapshot.profiles as profile (profile.id)}
        <div class="membership">
          <div class="who">
            <div class="name">
              <strong>{profile.provider === 'tailscale' ? 'Tailscale' : 'ZeroTier'}</strong>
              {#if profile.state === 'login'}
                {#if !canSignIn(profile)}<StatusPill status="busy" label="Connecting…" />{/if}
              {:else if profile.state === 'approve'}
                <StatusPill wrap status="warning" label={`Approve this device in your network. ${profile.detail}`} />
              {:else if profile.state === 'online'}
                <StatusPill wrap status="ready" label={`Connected · ${profile.detail}`} />
              {:else if profile.state === 'error'}
                <StatusPill wrap status="error" label={hostText(profile.detail)} />
              {:else}
                <StatusPill wrap status="busy" label={profile.detail || 'Connecting…'} />
              {/if}
            </div>
            {#if profile.network}<span class="network muted" class:mono={profile.provider === 'zerotier'}>{profile.network}</span>{/if}
            {#if profile.provider === 'zerotier'}
              <label class="check"><input type="checkbox" disabled={busy} checked={!!profile.acceptRoutes}
                onchange={(event) => {
                  const acceptRoutes = event.currentTarget.checked;
                  event.currentTarget.checked = !!profile.acceptRoutes;
                  void mutate(() => api.health.changeNetwork({routes: profile.id, acceptRoutes}), false);
                }} />Accept subnet routes on this network</label>
            {:else if profile.acceptRoutes}
              <span class="network muted">Accept subnet routes on this network</span>
            {/if}
          </div>
          <div class="actions">
            {#if profile.state === 'login' && canSignIn(profile)}
              <Button size="sm" disabled={busy} onclick={() => signIn(profile.id)}>
                {profile.again ? 'Sign in again' : 'Sign in to Tailscale'}
              </Button>
            {/if}
            <button type="button" class="action remove" disabled={busy} onclick={() => remove(profile)}>Remove</button>
          </div>
        </div>
      {/each}
      {#if supported && snapshot.loopbackOnly}
        <p role="status"><span>Listen address</span> · <span>This PC only</span></p>
      {:else if supported && !ready}
        {#if configured}
          <p role="status">Restart required</p>
          <span use:returnFocus><Button disabled={saving || busy} onclick={onrestart}>Restart Rubylight</Button></span>
        {:else}
          <p role="status">Play over the internet is off</p>
          <span use:returnFocus><Button disabled={saving || busy} onclick={onenable}>Turn on Play over the internet</Button></span>
        {/if}
      {:else if supported}
        <Field label="Network" id="network-provider">
          <select class="select" id="network-provider" value={provider} disabled={busy} onchange={async (event) => {
            selectProvider(event.currentTarget.value);
            await tick();
            if (!limit) idField?.focus();
          }}>
            {#if snapshot.tailscale}<option value="tailscale">Tailscale</option>{/if}
            {#if snapshot.zerotier}<option value="zerotier">ZeroTier</option>{/if}
          </select>
        </Field>
        {#if provider === 'zerotier'}
          <Field label="Network ID (16 hex digits)" id="network"
            hint={network && !request && !limit ? 'Enter a managed 16-digit ZeroTier network ID' : undefined}>
            <input class="input mono" id="network" bind:this={idField} value={network} disabled={busy} spellcheck="false" autocomplete="off"
              aria-invalid={!!network && !request} aria-describedby={network && !request && !limit ? 'network-hint' : undefined}
              oninput={(event) => {
                const input = event.currentTarget;
                network = compactId(input.value);
                if (input.value !== network) input.value = network;
              }} />
          </Field>
        {/if}
        <Disclosure variant="inline" title="Advanced" bind:open={advanced}>
          <div class="advanced">
            {#if provider === 'tailscale'}
              <Field label="Coordination server URL (optional)" id="network-server">
                <input class="input" id="network-server" bind:value={network} disabled={busy} spellcheck="false" autocomplete="off" maxlength={256} />
              </Field>
            {/if}
            <label class="check"><input type="checkbox" disabled={busy} bind:checked={acceptRoutes} />
              Accept subnet routes on this network
            </label>
          </div>
        </Disclosure>
        {#if limit}<p class="muted" role="status">{hostText(limit)}</p>{/if}
        <button type="button" class="action add" disabled={busy || !!limit || !request} onclick={add}>Add network</button>
      {/if}
      {#if problem || refreshProblem}<p class="notice danger" role="alert">{problem || refreshProblem}</p>{/if}
    </div>
  </Panel>
{:else if localOnly}
  <Panel title="Private networks" level={3}>
    <p class="muted">Manage private networks in the console opened on the PC itself.</p>
  </Panel>
{/if}

<style>
  /* One flat list for `keepRowFocus`: the networks are rows with a line between them, the form follows. */
  .stack {
    gap: var(--space-4);
    font-size: var(--text-sm);
  }
  .stack > :global(:is(.field, .disclosure)) {
    max-width: 30rem;
  }
  .membership {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-3);
    padding-block-end: var(--space-4);
    border-bottom: 1px solid var(--line);
  }
  .who {
    display: grid;
    flex: 1 1 13rem;
    gap: 2px;
    min-width: 0;
  }
  .name {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1) var(--space-3);
  }
  /* The same round ends on one line, and corners that clear the words on three. */
  .name > :global(.pill) {
    border-radius: var(--radius);
  }
  strong {
    font-weight: var(--weight-semibold);
  }
  .network {
    font-size: var(--text-xs);
    overflow-wrap: anywhere;
  }
  .actions {
    display: flex;
    flex-wrap: wrap;
    gap: var(--space-2);
    margin-inline-start: auto;
  }
  .check {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    width: fit-content;
    min-height: var(--control-height);
    cursor: pointer;
  }
  .check:has(:disabled) {
    cursor: default;
  }
  .advanced {
    display: grid;
    gap: var(--space-3);
    padding-block-start: var(--space-2);
  }
  .input[aria-invalid='true'] {
    border-color: var(--danger);
  }
  /* Button.svelte's look on native buttons: PrivateNetworks.test.mjs reads these two as plain markup. */
  .action {
    justify-self: start;
    max-width: 100%;
    min-height: var(--control-height);
    padding: var(--space-2) calc(var(--space-4) + 2px);
    border: 1px solid transparent;
    border-radius: var(--radius);
    background: var(--control);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    line-height: 1.3;
    overflow-wrap: break-word;
    cursor: pointer;
  }
  .remove {
    padding-inline: calc(var(--space-3) + 2px);
    color: var(--danger);
  }
  .remove:hover {
    background: var(--danger-soft);
  }
  .add {
    background: var(--accent);
    color: var(--accent-ink);
  }
  .add:hover {
    background: var(--accent-strong);
  }
  .action:disabled {
    background: var(--sunken);
    color: var(--muted);
    cursor: not-allowed;
  }
</style>
