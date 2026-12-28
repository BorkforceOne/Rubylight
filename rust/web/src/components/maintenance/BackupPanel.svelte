<script lang="ts">
  import { onDestroy } from 'svelte';
  import Banner from '../Banner.svelte';
  import Button from '../Button.svelte';
  import Toggle from '../Toggle.svelte';
  import { api, type BackupInspection } from '../../lib/api';
  import { confirm, failed, notify } from '../../lib/feedback.svelte';
  import { session } from '../../lib/session.svelte';
  import { backupFileName, changeLabel, fileProblem, restoreFailure, restoreNote } from './backup';
  import { backAfterRestart } from './host';
  import RestartDelay from './RestartDelay.svelte';
  import FailureText from '../FailureText.svelte';
  import Topic from './Topic.svelte';
  import { reason } from './util';

  let secrets = $state(false);
  let exporting = $state(false);
  let checking = $state(false);
  let restoring = $state(false);
  let late = $state(false);
  let saved: string | undefined;
  let fileError = $state('');
  let restoreWarning = $state('');
  let inspection = $state<BackupInspection | null>(null);
  let fileInput = $state<HTMLInputElement>();
  let alive = true;
  onDestroy(() => (alive = false));

  async function download() {
    const includeSecrets = secrets;
    if (includeSecrets) {
      const ok = await confirm({
        title: 'Include secrets?',
        message:
          'The file will hold this PC’s pairing identity, the paired devices’ certificates, the console sign-in, API tokens and webhook secrets. Anyone with the file can pose as this PC to your devices. Keep it somewhere private.',
        confirm: 'Download with secrets',
        danger: true,
      });
      if (!ok) return;
    }
    exporting = true;
    try {
      const blob = await api.backup.export(includeSecrets);
      const url = URL.createObjectURL(blob);
      const link = document.createElement('a');
      link.href = url;
      link.download = backupFileName(includeSecrets);
      document.body.append(link);
      link.click();
      link.remove();
      setTimeout(() => URL.revokeObjectURL(url), 10_000);
    } catch (error) {
      failed('The backup failed', error, 'danger');
    } finally {
      exporting = false;
    }
  }

  async function check(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    inspection = null;
    fileError = fileProblem(file);
    if (fileError) return;
    checking = true;
    try {
      inspection = await api.backup.inspect(file);
    } catch (error) {
      fileError = reason(error);
    } finally {
      checking = false;
    }
  }

  async function restore() {
    if (!inspection) return;
    const ok = await confirm({
      title: 'Restore these settings?',
      message: restoreNote(inspection),
      confirm: 'Restore and restart',
      danger: inspection.summary.secrets,
    });
    if (!ok) return;
    restoring = true;
    try {
      saved = (await api.backup.restore(inspection.token)).saved;
      // The host has just saved a new snapshot. Earlier advice about the newest one is obsolete.
      restoreWarning = '';
    } catch (error) {
      restoring = false;
      failed('The restore failed', error, 'danger');
      return;
    }
    const back = await backAfterRestart(() => alive);
    if (!alive) return;
    restoring = false;
    inspection = null;
    if (back) finishRestore();
    else late = true;
  }

  function finishRestore() {
    late = false;
    restoreWarning = session.metadata?.warnings.find((w) => w.code === 'settings_restore')?.message ?? '';
    if (!restoreWarning) {
      // The pre-restore snapshot is the rollback handle if the restored settings misbehave.
      notify(`Settings restored. Your previous settings were saved as ${saved ?? 'a backup'}.`, 'info');
    }
  }
</script>

<!-- Troubleshoot's settings backup (/troubleshoot#backup); the tray's Restore settings opens it. -->
<Topic
  id="backup"
  title="Settings backup"
  text="One file with the settings, apps, covers, each device’s own settings, game settings files and webhooks. Restore it here on this PC or another one."
>
  {#snippet actions()}
    {#if !late}
      <Button icon="download" busy={exporting} disabled={restoring} onclick={download}>Download backup</Button>
      <Button icon="upload" busy={checking} disabled={restoring || exporting} onclick={() => fileInput?.click()}>Restore from file</Button>
    {/if}
  {/snippet}
  <Toggle
    bind:checked={secrets}
    disabled={exporting}
    label="Include pairing identity and sign-in"
    hint="Secrets: this PC’s pairing certificate and key, paired devices, console sign-in, API tokens and webhook secrets. Without them, a restore keeps this PC’s own."
  />
  {#if secrets}
    <Banner tone="warn">Anyone with this file can pose as this PC to your paired devices and sign in to this console. Keep it private.</Banner>
  {/if}
  <input
    bind:this={fileInput}
    class="visually-hidden"
    type="file"
    accept=".zip,application/zip"
    tabindex="-1"
    aria-label="Restore from file"
    onchange={check}
  />
  {#if restoreWarning}
    <!-- A cut-off restore can leave mixed settings. Keep the host's rollback instructions in view. -->
    <Banner tone="danger" live ondismiss={() => (restoreWarning = '')}>
      <FailureText {...restoreFailure(restoreWarning)} />
    </Banner>
  {/if}
  {#if fileError}
    <Banner tone="danger" live ondismiss={() => (fileError = '')}>
      <FailureText title="This file can’t be restored." detail={fileError} />
    </Banner>
  {/if}
  {#if late}
    <RestartDelay onready={finishRestore} />
  {/if}
  {#if inspection}
    <div class="review" aria-live="polite">
      <p>{restoreNote(inspection)}</p>
      <dl class="facts">
        {#each inspection.summary.changes as change (change.item)}
          <dt>{changeLabel(change.item)}</dt>
          <dd>{change.detail}</dd>
        {/each}
      </dl>
      <div class="row">
        <Button variant={inspection.summary.secrets ? 'danger' : 'primary'} busy={restoring} onclick={restore}>Restore and restart</Button>
        <Button variant="ghost" disabled={restoring} onclick={() => (inspection = null)}>Cancel</Button>
      </div>
    </div>
  {/if}
</Topic>

<style>
  .review {
    display: grid;
    gap: var(--space-3);
    padding: var(--space-4);
    border-radius: var(--radius);
    background: var(--sunken);
    font-size: var(--text-sm);
  }
</style>
