<script lang="ts">
  import Unavailable from '../components/Unavailable.svelte';
  import { linuxHost, windowsHost, MAC_UNAVAILABLE, macHost } from '../lib/platform';
  import Button from '../components/Button.svelte';
  import PageHeader from '../components/PageHeader.svelte';
  import Panel from '../components/Panel.svelte';
  import CoopHelpPanel from '../components/maintenance/CoopHelpPanel.svelte';
  import BackupPanel from '../components/maintenance/BackupPanel.svelte';
  import CrashPanel from '../components/maintenance/CrashPanel.svelte';
  import DisplaysPanel from '../components/maintenance/DisplaysPanel.svelte';
  import HostPanel from '../components/maintenance/HostPanel.svelte';
  import UsbipDoctorPanel from '../components/maintenance/UsbipDoctorPanel.svelte';
  import WindowsSessionPanel from '../components/maintenance/WindowsSessionPanel.svelte';
</script>

<!-- Troubleshoot (/troubleshoot, under Advanced): putting Rubylight and the PC right again. Each topic is
     one line of a surface (Topic.svelte) that opens up when it has more to say. Help has the log analysis
     and the support bundle; updates, wake, sleep and sign-in are in Settings, with the Vulkan HDR layer
     and RTSS. -->
<div class="page">
  {#snippet logs()}<Button href="/logs" icon="logs">View logs</Button>{/snippet}
  {#if macHost}
    <PageHeader title="Troubleshoot" subtitle="Restart and settings backup." actions={logs} />
  {:else if linuxHost}
    <PageHeader title="Troubleshoot" subtitle="Restart, displays, crash reports and settings backup." actions={logs} />
  {:else}
    <PageHeader title="Troubleshoot" subtitle="Restart, displays, co-op, crash reports and settings backup.">
      {#snippet actions()}{@render logs()}{/snippet}
    </PageHeader>
  {/if}
  <Panel flush>
    <HostPanel />
  </Panel>
  {#if !macHost}
    <DisplaysPanel />
  {/if}
  {#if windowsHost}
    <Panel title="Windows and drivers" flush>
      <WindowsSessionPanel />
      <UsbipDoctorPanel />
      <CoopHelpPanel />
    </Panel>
  {:else if linuxHost}
    <Panel title="USB devices" flush><UsbipDoctorPanel /></Panel>
  {/if}
  {#if !macHost}
  <Panel title="Reports and backup" flush>
    <CrashPanel />
    <BackupPanel />
  </Panel>
  {:else}
    <Unavailable title="USB devices" text={MAC_UNAVAILABLE.usb} />
    <Panel title="Backup" flush><BackupPanel /></Panel>
  {/if}
</div>

<style>
  .page {
    display: grid;
    gap: var(--space-5);
    min-width: 0;
  }
</style>
