<script lang="ts">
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
  <PageHeader title="Troubleshoot" subtitle="Restart, displays, co-op, crash reports and settings backup.">
    {#snippet actions()}<Button href="/logs" icon="logs">View logs</Button>{/snippet}
  </PageHeader>
  <Panel flush>
    <HostPanel />
  </Panel>
  <DisplaysPanel />
  <Panel title="Windows and drivers" flush>
    <WindowsSessionPanel />
    <UsbipDoctorPanel />
    <CoopHelpPanel />
  </Panel>
  <Panel title="Reports and backup" flush>
    <CrashPanel />
    <BackupPanel />
  </Panel>
</div>

<style>
  .page {
    display: grid;
    gap: var(--space-5);
    min-width: 0;
  }
</style>
