<script lang="ts">
  import { onMount } from 'svelte';
  import { linuxHost, windowsHost } from '../../lib/platform';
  import Button from '../Button.svelte';
  import Disclosure from '../Disclosure.svelte';
  import Icon from '../Icon.svelte';
  import LoadState from '../LoadState.svelte';
  import { api, type UsbipDiagnosis, type UsbipHealthStatus, type UsbipRepairOutcome } from '../../lib/api';
  import { confirm, failed, notify } from '../../lib/feedback.svelte';
  import Topic from './Topic.svelte';
  import { reason } from './util';

  let { initial = null }: { initial?: UsbipDiagnosis | null } = $props();

  let loaded = $state<UsbipDiagnosis | null>(null);
  const diagnosis = $derived(loaded ?? initial);
  let lastOutcome = $state<UsbipRepairOutcome | null>(null);
  let loadError = $state('');
  let checking = $state(false);
  let repairing = $state(false);

  const statusPill = (status: UsbipHealthStatus): { status: 'ready' | 'warning' | 'error' | 'idle'; label: string } => {
    switch (status) {
      case 'healthy':
        return { status: 'ready', label: 'Healthy' };
      case 'needs_repair':
        return { status: 'error', label: 'Needs repair' };
      case 'restart_required':
        return { status: 'warning', label: 'Restart required' };
      case 'not_installed':
        return { status: 'idle', label: 'Not installed' };
    }
  };

  const service = $derived(diagnosis?.probe.ude_service);
  const leftovers = $derived(diagnosis?.probe.legacy_vhci_leftovers.length ?? 0);
  const fixes = $derived(Object.values(diagnosis?.plan ?? {}).some(Boolean));
  /** A finding to act on stands in the open; that all is well needs no words beyond the summary. */
  const problems = $derived(diagnosis?.findings.filter((finding) => finding.severity !== 'ok') ?? []);
  const passed = $derived(diagnosis?.findings.filter((finding) => finding.severity === 'ok') ?? []);

  async function load() {
    checking = true;
    try {
      const response = await api.usb.doctor();
      loaded = response.diagnosis;
      loadError = '';
    } catch (error) {
      loadError = reason(error);
    } finally {
      checking = false;
    }
  }

  async function repair() {
    if (!diagnosis || repairing) return;
    const actionLabel = diagnosis.status === 'not_installed' ? 'Install USB/IP driver' : 'Repair USB/IP driver';
    const ok = await confirm({
      title: `${actionLabel}?`,
      message:
        'Rubylight removes what older USB drivers left behind, then installs or restarts the one it comes with (usbip-win2). Stop every stream first.',
      confirm: diagnosis.status === 'not_installed' ? 'Install' : 'Repair',
    });
    if (!ok) return;
    repairing = true;
    try {
      const response = await api.usb.repairDoctor();
      lastOutcome = response.outcome;
      loaded = response.diagnosis;
      loadError = '';
      if (response.outcome.restart_required) {
        notify('USB/IP repair completed. Restart Windows to finish.', 'warn');
      } else {
        notify('USB/IP repair completed.', 'ok');
      }
    } catch (error) {
      failed('USB/IP repair failed', error);
    } finally {
      repairing = false;
    }
  }

  onMount(() => {
    if (!diagnosis) void load();
  });
</script>

<!-- The shared usbip-win2 driver and virtual USB hub behind USB forwarding, Steam Deck controllers and
     DualSense USB haptics, with what older USB/IP installs left behind. -->
<Topic id="usb" title="USB/IP driver" state={diagnosis ? statusPill(diagnosis.status) : null} text={diagnosis?.summary}>
  {#snippet actions()}
    {#if diagnosis}
      {#if windowsHost && fixes}
        <Button variant="primary" busy={repairing} disabled={!diagnosis.can_repair || checking} onclick={repair}>
          {diagnosis.status === 'not_installed' ? 'Install USB/IP' : 'Repair USB/IP'}
        </Button>
      {/if}
      <Button icon="refresh" busy={checking} disabled={repairing} onclick={load}>
        Check again<span class="visually-hidden">: USB/IP driver</span>
      </Button>
    {/if}
  {/snippet}
  {#if diagnosis}
    {#if loadError}
      <LoadState error={loadError} what="USB/IP health" stale onretry={load} />
    {/if}
    {#if problems.length}
      <ul class="findings">
        {#each problems as finding, i (`${finding.code}-${i}`)}
          <li class={finding.severity}>
            <Icon name="alert" size={18} />
            <div>
              <strong><span class="visually-hidden">{finding.severity === 'warning' ? 'Warning: ' : 'Error: '}</span>{finding.title}</strong>
              <p>{finding.detail}</p>
            </div>
          </li>
        {/each}
      </ul>
    {/if}
    {#if diagnosis.repair_blocked_reason}
      <p class="hint" role="status">{diagnosis.repair_blocked_reason}</p>
    {/if}
    {#if lastOutcome && lastOutcome.steps.length > 0}
      <div class="outcome">
        <h4>Last repair</h4>
        <ul class="steps">
          {#each lastOutcome.steps as step}
            <li>{step}</li>
          {/each}
        </ul>
      </div>
    {/if}
    <Disclosure variant="inline" title="Driver details">
      <dl class="facts">
        {#if linuxHost}
          <dt>Kernel driver</dt>
          <dd>vhci_hcd</dd>
        {:else}
        <dt>Driver version</dt>
        <dd>{diagnosis.probe.installed_version ?? 'Not installed'} (expected {diagnosis.probe.expected_version})</dd>
        <dt>usbip.exe client</dt>
        <dd class:warn={!diagnosis.probe.client_exe_present}>{diagnosis.probe.client_exe_present ? 'Present' : 'Missing'}</dd>
        <dt>usbip2_ude service</dt>
        <dd class:warn={!service?.running}>{service?.present ? service.state : 'Not installed'}</dd>
        <dt>Legacy leftovers</dt>
        <dd class:warn={leftovers > 0}>{leftovers ? `${leftovers} found` : 'None'}</dd>
        {/if}
        {#each passed as finding, i (`${finding.code}-${i}`)}
          <dt>{finding.title}</dt>
          <dd>{finding.detail}</dd>
        {/each}
      </dl>
    </Disclosure>
  {:else}
    <LoadState error={loadError} what="USB/IP driver health" onretry={load} />
  {/if}
</Topic>

<style>
  .findings {
    display: grid;
    gap: var(--space-3);
    margin: 0;
    padding: 0;
    list-style: none;
    font-size: var(--text-sm);
    line-height: var(--leading-snug);
  }
  .findings li {
    display: grid;
    grid-template-columns: 18px minmax(0, 1fr);
    gap: var(--space-3);
    color: var(--danger);
  }
  .findings .warning {
    color: var(--warn);
  }
  .findings strong {
    color: var(--ink);
    font-weight: var(--weight-semibold);
  }
  .findings p,
  .hint {
    max-width: 72ch;
    color: var(--ink-2);
    font-size: var(--text-sm);
    overflow-wrap: anywhere;
  }
  .warn {
    color: var(--warn);
  }
  .outcome h4 {
    margin-bottom: var(--space-1);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
  }
  .steps {
    margin: 0;
    padding-inline-start: var(--space-4);
    color: var(--ink-2);
    font-size: var(--text-sm);
  }
</style>
