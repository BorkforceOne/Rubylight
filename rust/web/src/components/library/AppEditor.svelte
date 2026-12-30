<script lang="ts">
  import { onMount, tick, untrack } from 'svelte';
  import Button from '../Button.svelte';
  import Field from '../Field.svelte';
  import TristateField from '../TristateField.svelte';
  import Icon from '../Icon.svelte';
  import PageHeader from '../PageHeader.svelte';
  import Panel from '../Panel.svelte';
  import PathPicker from '../PathPicker.svelte';
  import { linuxHost, macHost, windowsHost } from '../../lib/platform';
  import { backgroundSwitchLocked } from '../../lib/background-start';
  import BackgroundGameHint from '../BackgroundGameHint.svelte';
  import Toggle from '../Toggle.svelte';
  import CoverPicker from './CoverPicker.svelte';
  import GameStudioHeader from './GameStudioHeader.svelte';
  import HdrDisplayCard from './HdrDisplayCard.svelte';
  import RecentClips from '../dvr/RecentClips.svelte';
  import { gameActivity } from './game-activity';
  import { studioFacts } from './game-studio';
  import DetachedList from './DetachedList.svelte';
  import DisplaySettings from './DisplaySettings.svelte';
  import NumberField from './NumberField.svelte';
  import PrepCommands from './PrepCommands.svelte';
  import MenuCommands from './MenuCommands.svelte';
  import VideoSettings from './VideoSettings.svelte';
  import CouchSettings from './CouchSettings.svelte';
  import LosslessSettings from './LosslessSettings.svelte';
  import RadeonSettings from './RadeonSettings.svelte';
  import RtxSettings from './RtxSettings.svelte';
  import GameFiles from './GameFiles.svelte';
  import GameSettingsFiles from './GameSettingsFiles.svelte';
  import GameOverrides from './GameOverrides.svelte';
  import { gameOverrides } from './game-overrides';
  import DeviceOverrides from './DeviceOverrides.svelte';
  import PlayTogether from './PlayTogether.svelte';
  import DisclosureMeta from '../settings/DisclosureMeta.svelte';
  import { api, type App, type SessionStatus, type SessionHistoryEntry } from '../../lib/api';
  import { confirm, failed, notify } from '../../lib/feedback.svelte';
  import { session } from '../../lib/session.svelte';
  import { guardNavigation, link, query } from '../../lib/router.svelte';
  import { commandFor, coverKey } from '../../lib/paths';
  import { canPauseAndPlay, type PauseOffer, closeApp, confirmClose, coverPath, isRunningApp, launchApp, runningName, saveApp } from './app';
  import { AppDraft, blankGamePair, FLAGS, type FlagKey, type NumberKey } from './draft.svelte';
  import { LAUNCHER_NAMES, deleteMessage, launcherOf } from './selection.svelte';

  let {
    app,
    splitScreen,
    onsplit,
    position,
    status,
    offer = null,
    reordering = false,
    onsaved,
    onconflict,
    onmove,
    ondeleted,
    onstatus,
  }: {
    /** Missing for a new app. */
    app?: App;
    splitScreen?: App;
    onsplit?: (app: App) => void;
    /** Where the app sits in the library; null when it cannot move. */
    position: { index: number; count: number } | null;
    status: SessionStatus | null;
    offer?: PauseOffer | null;
    /** An order change from the grid is still being saved. */
    reordering?: boolean;
    onsaved: (uuid: string, created: boolean) => Promise<void>;
    onconflict?: (uuid: string) => Promise<string | undefined>;
    onmove: (uuid: string, delta: -1 | 1) => Promise<void>;
    ondeleted: (uuid: string) => void;
    onstatus: () => void;
  } = $props();

  const uid = $props.id();
  /** Where every app's behavior defaults are: Settings › Games, App behavior. */
  const APP_BEHAVIOR = '/settings/games#app-behavior';
  const draft = new AppDraft(untrack(() => app ?? (windowsHost && query('pair') === 'games' ? blankGamePair() : undefined)));
  const pair = $derived(draft.app['split-games']);
  const sides = ['first', 'second'] as const;
  const sharedDisplay = 'One entry starts both games. The stream shows the full desktop and mixes audio from both games.';
  // Keep the blank baseline so the user must review and save a new entry.
  untrack(() => {
    if (!app && splitScreen) draft.app = { ...splitScreen };
  });

  let saving = $state(false);
  let attemptedSave = $state(false);
  /** Somebody else has changed the app since this form took it up: Discard goes to their version. */
  let outdated = false;
  /** 'launch', 'close', 'delete' or 'move' while a request is out. */
  let busy = $state('');

  const isNew = $derived(!draft.saved.uuid);
  const savedName = $derived(draft.saved.name.trim());
  const running = $derived(runningName(status));
  const isRunning = $derived(!isNew && isRunningApp(status, draft.saved));
  /** The launcher that starts this game, by the marks its sync or import left; null for the user's own programs. */
  const launcher = $derived(app ? launcherOf(app) : null);
  const launcherName = $derived(launcher ? LAUNCHER_NAMES[launcher] : '');
  /** The launcher that starts the game through its own command; a game folder's program starts itself. */
  const startedBy = $derived(launcher && launcher !== 'local' && launcher !== 'rom' ? launcherName : '');
  /** The sync that added this app and still owns it, by its launcher's name: saving makes the app the user's. */
  const syncName = $derived.by(() => {
    const sync = String(app?.['synced-by'] ?? '');
    if (sync === 'steam') return 'Steam';
    if (sync === 'playnite') return 'Playnite';
    if (sync === 'launcher') return launcher === 'local' ? 'game folder' : launcherName || 'launcher';
    return '';
  });
  const customized = $derived.by(() => {
    const radeonProfile = draft.text('radeon-profile').trim();
    return {
      prep: draft.prep.filter((row) => row.do.trim() || row.undo.trim()).length + (draft.flag('exclude-global-prep-cmd') ? 1 : 0),
      menu: draft.menu.filter((row) => row.name.trim() || row.cmd.trim() || row.undo.trim()).length + (draft.flag('exclude-global-menu-cmd') ? 1 : 0),
      behavior:
        (['elevated', 'auto-detach', 'wait-all', 'allow-client-commands', 'exclude-global-state-cmd', 'background-stream'] as FlagKey[])
          .filter((key) => draft.flag(key) !== FLAGS[key]).length +
        (draft.tristate('terminate-on-pause') !== '' ? 1 : 0) +
        (draft.number('exit-timeout') !== undefined ? 1 : 0),
      display:
        (draft.tristate('gamescope') !== '' ? 1 : 0) +
        (['virtual-display-primary', 'use-app-identity', 'per-client-app-identity'] as FlagKey[])
          .filter((key) => draft.flag(key) !== FLAGS[key]).length +
        (draft.virtualDisplay() !== '' ? 1 : 0) +
        (['virtual-display-layout', 'display-output', 'dd-configuration-option', 'capture-window', 'capture-window-exe', 'capture-window-title', 'capture-window-closed', 'capture-window-frame'] as const)
          .filter((key) => !(pair && key === 'capture-window') && draft.text(key).trim() !== '').length +
        (draft.number('scale-factor') !== undefined ? 1 : 0),
      video:
        (['prefer-10bit-sdr', 'native-pen-touch'] as const).filter((key) => draft.tristate(key) !== '').length +
        (['frame-generation-mode', 'gamepad'] as const).filter((key) => draft.text(key).trim() !== '').length +
        (draft.flag('gen1-framegen-fix') ? 1 : 0),
      couch:
        (['play-audio-on-pc', 'audio-night-mode', 'audio-headphone-surround', 'couch-menu'] as const).filter((key) => draft.tristate(key) !== '').length +
        (['couch-menu-open-with', 'couch-menu-controller-chord', 'couch-menu-keyboard-chord'] as const)
          .filter((key) => draft.text(key).trim() !== '').length +
        (['couch-menu-hold-ms', 'couch-menu-corner-hold-ms'] as const).filter((key) => draft.number(key) !== undefined).length,
      radeon: radeonProfile ? (radeonProfile.toLowerCase() === 'custom' ? Math.max(1, draft.radeon.filter((row) => row.id.trim() !== '').length) : 1) : 0,
      files: draft.files.filter((row) => row.path.trim() !== '').length,
      settingsFiles: draft.settingsFiles.filter((row) => row.value.trim() !== '').length,
      devices: draft.devices().length,
      lossless:
        (draft.flag('lossless-scaling-enabled') ? 1 : 0) +
        (draft.text('lossless-scaling-profile').trim() !== '' ? 1 : 0) +
        (draft.tristate('lossless-scaling-legacy-auto-detect') !== '' ? 1 : 0) +
        (['lossless-scaling-target-fps', 'lossless-scaling-rtss-limit', 'lossless-scaling-launch-delay'] as const)
          .filter((key) => draft.number(key) !== undefined).length,
      rtx:
        (draft.tristate('rtx-hdr') !== '' ? 1 : 0) +
        (draft.tristate('rtx-video') !== '' ? 1 : 0) +
        (['rtx-hdr-sdr-brightness', 'rtx-hdr-contrast', 'rtx-hdr-saturation', 'rtx-hdr-middle-gray', 'rtx-video-intensity', 'rtx-video-scale'] as const)
          .filter((key) => draft.number(key) !== undefined).length,
    };
  });

  // Follow a reload of the library while this form has no edits of its own.
  $effect(() => {
    const latest = app;
    untrack(() => {
      if (latest && !saving && !draft.changed && !draft.matches(latest)) draft.reset(latest);
    });
  });

  // Keep drafts until the user agrees to leave, including browser history and programmatic navigation.
  $effect(() => {
    if (!draft.changed) return;
    const beforeUnload = (event: BeforeUnloadEvent) => event.preventDefault();
    const unguard = guardNavigation(() => confirm({
      title: 'Discard changes?',
      message: `The changes you made to ${savedName || 'this app'} are not saved.`,
      confirm: 'Discard',
    }));
    window.addEventListener('beforeunload', beforeUnload);
    return () => {
      window.removeEventListener('beforeunload', beforeUnload);
      unguard();
    };
  });

  async function save(event: SubmitEvent) {
    event.preventDefault();
    attemptedSave = true;
    if (!draft.changed || draft.invalid || saving) return;
    saving = true;
    const record = draft.record();
    const created = !record.uuid;
    // A new cover for a Playnite game goes to Playnite too, or its sync
    // would bring back the old one.
    const playniteId = record['playnite-id'];
    const key = coverPath(record) !== coverPath(draft.saved) ? coverKey(coverPath(record)) : '';
    // Saving hands a synced game over to the user: its sync no longer renames or removes it.
    const handedOver = syncName;
    try {
      const result = await saveApp(record, async () => {
        outdated = true;
        return onconflict?.(String(record.uuid));
      });
      if (!result) return;
      const id = record.uuid ?? result.uuid;
      draft.markSaved({ ...record, uuid: id, revision: result.revision });
      attemptedSave = false;
      outdated = false;
      if (handedOver) notify(`Saved ${record.name.trim()}. The ${handedOver} sync keeps it as you saved it.`, 'info');
      if (typeof playniteId === 'string' && playniteId && key) {
        try {
          await api.playnite.setCover(playniteId, key);
        } catch (error) {
          failed('Setting the cover in Playnite failed', error);
        }
      }
      await onsaved(id, created);
    } catch (error) {
      failed('Saving the app failed', error, 'danger');
    } finally {
      saving = false;
      void keepFocus();
    }
  }

  /** Save and Discard leave with the bar they sit in; the keyboard stays with this game. */
  async function keepFocus() {
    await tick();
    if (document.activeElement === document.body) formEl?.focus({ preventScroll: true });
  }

  async function discard() {
    const name = savedName || draft.app.name.trim() || 'this app';
    const ok = await confirm({
      title: `Discard changes to ${name}?`,
      message: `Your unsaved edits to ${name} are lost. Rubylight keeps ${name} as it is saved now.`,
      confirm: 'Discard',
      danger: true,
    });
    if (!ok) return;
    attemptedSave = false;
    draft.reset(outdated && app ? app : draft.saved);
    outdated = false;
    void keepFocus();
  }

  // Panels holding a problem open themselves, so a collapsed panel never hides why Save is off.
  let behaviorOpen = $state(false);
  let couchOpen = $state(false);
  let displayOpen = $state(false);
  let losslessOpen = $state(false);
  let rtxOpen = $state(false);
  let menuOpen = $state(false);
  let radeonOpen = $state(false);
  let filesOpen = $state(false);
  let settingsFilesOpen = $state(false);
  let devicesOpen = $state(false);
  let overridesOpen = $state(query('edit') === 'overrides');
  let streamOpen = $state(query('edit') === 'overrides');
  let editOpen = $state(false);
  let history = $state<SessionHistoryEntry[]>([]);
  let overridesVisited = $state(false);
  const overrides = $derived(gameOverrides(draft.app));
  // Read once for both the game and its per-device previews.
  let host = $state<Record<string, unknown> | null>(null);
  let hostError = $state('');
  async function loadHost() {
    hostError = '';
    try {
      host = await api.config.get();
    } catch (error) {
      hostError = error instanceof Error ? error.message : String(error);
    }
  }
  onMount(() => {
    if (!isNew) {
      // Launcher time is authoritative. History is optional on an older PC.
      void api.sessions.history().then(data => { history = data.sessions ?? []; }).catch(() => {});
    }
    if (overridesOpen) void tick().then(() => {
      const summary = formEl?.querySelector<HTMLElement>('#game-overrides > summary');
      summary?.focus({ preventScroll: true });
      summary?.scrollIntoView({ block: 'nearest' });
    });
  });
  // The host profile is only needed when the stream controls are visible.
  let requested = false;
  $effect(() => {
    if ((isNew || streamOpen) && !requested) {
      requested = true;
      void loadHost();
    }
  });
  // Once visited, retain invalid input text when the panel folds.
  $effect(() => { if (overridesOpen) overridesVisited = true; });
  let formEl = $state<HTMLFormElement>();
  const numberProblems = (...keys: NumberKey[]) => keys.filter((key) => draft.numberError(key) !== '').length;
  const behaviorProblems = $derived(numberProblems('exit-timeout'));
  const couchProblems = $derived(numberProblems('couch-menu-hold-ms', 'couch-menu-corner-hold-ms'));
  const displayProblems = $derived(numberProblems('scale-factor'));
  const losslessProblems = $derived(numberProblems('lossless-scaling-target-fps', 'lossless-scaling-rtss-limit', 'lossless-scaling-launch-delay'));
  const rtxProblems = $derived(numberProblems('rtx-hdr-sdr-brightness', 'rtx-hdr-contrast', 'rtx-hdr-saturation', 'rtx-hdr-middle-gray', 'rtx-video-intensity', 'rtx-video-scale'));
  const settingsFilesProblems = $derived((draft.settingsFilesError ? 1 : 0) + (draft.settingsRegistryError ? 1 : 0));
  const devicesProblems = $derived((draft.devicesError ? 1 : 0) + (Object.values(draft.cascadeInvalid).some(Boolean) ? 1 : 0));
  $effect(() => { if (behaviorProblems) behaviorOpen = true; });
  $effect(() => { if (couchProblems) couchOpen = true; });
  $effect(() => { if (displayProblems) displayOpen = true; });
  $effect(() => { if (losslessProblems) losslessOpen = true; });
  $effect(() => { if (rtxProblems) rtxOpen = true; });
  $effect(() => { if (draft.menuError) menuOpen = true; });
  $effect(() => { if (draft.radeonError) radeonOpen = true; });
  $effect(() => { if (draft.filesError) filesOpen = true; });
  $effect(() => { if (settingsFilesProblems) settingsFilesOpen = true; });
  $effect(() => { if (devicesProblems) devicesOpen = true; });

  /** Open every panel with a problem and bring the first one into view. */
  async function reviewProblems() {
    const editProblems = Number(draft.nameMissing) + Object.keys(draft.pairErrors).length;
    if (editProblems) editOpen = true;
    if (draft.problems.length > editProblems) streamOpen = true;
    if (draft.gameOverrideInvalid) overridesOpen = true;
    if (draft.menuError) menuOpen = true;
    if (draft.radeonError) radeonOpen = true;
    if (draft.filesError) filesOpen = true;
    if (settingsFilesProblems) settingsFilesOpen = true;
    if (devicesProblems) devicesOpen = true;
    if (behaviorProblems) behaviorOpen = true;
    if (couchProblems) couchOpen = true;
    if (displayProblems) displayOpen = true;
    if (losslessProblems) losslessOpen = true;
    if (rtxProblems) rtxOpen = true;
    await tick();
    const target = formEl?.querySelector<HTMLElement>('.error, [aria-invalid="true"]');
    // A field may be inside a second, collapsed group of stream settings.
    for (let fold = target?.closest('details'); fold; fold = fold.parentElement?.closest('details')) {
      fold.open = true;
    }
    target?.scrollIntoView({ block: 'center' });
    formEl?.querySelector<HTMLElement>('input[aria-invalid="true"], select[aria-invalid="true"], textarea[aria-invalid="true"]')?.focus({ preventScroll: true });
  }

  /** A cover chosen in this visit: the stage shows it before it is saved. */
  let coverPreview = $state<string>();
  // The stage shows the cover being edited. The saved image is all the host can serve.
  const stageApp = $derived({
    ...draft.saved,
    'image-path': draft.cover() === coverPath(draft.saved) ? draft.saved['image-path'] : '',
    'cover-style': draft.text('cover-style'),
  } as App);

  async function launch(switching: PauseOffer | null = null) {
    busy = 'launch';
    await launchApp(draft.saved, switching);
    busy = '';
    onstatus();
  }

  async function close() {
    const launch = status?.launch;
    if (!(await confirmClose(running))) return;
    busy = 'close';
    await closeApp(launch);
    busy = '';
    onstatus();
  }

  async function remove() {
    const id = draft.saved.uuid;
    if (!id) return;
    const name = savedName || 'this app';
    const ok = await confirm({
      title: `Delete ${name}?`,
      message: deleteMessage(draft.saved),
      confirm: 'Delete',
      danger: true,
    });
    if (!ok) return;
    busy = 'delete';
    try {
      await api.apps.remove(id);
      draft.reset(draft.saved);
      ondeleted(id);
    } catch (error) {
      failed('Deleting the app failed', error, 'danger');
    } finally {
      busy = '';
    }
  }

  async function move(delta: -1 | 1) {
    const id = draft.saved.uuid;
    if (!id || reordering || busy === 'move') return;
    busy = 'move';
    await onmove(id, delta);
    busy = '';
  }
</script>

{#snippet flag(key: FlagKey, label: string, hint?: string, disabled = false)}
  <Toggle {label} {hint} {disabled} bind:checked={() => draft.flag(key), (value) => draft.setFlag(key, value)} />
{/snippet}

{#snippet foldMeta(count: number, invalid = 0)}
  {#if count > 0}<span class="own">{count} customized</span>{/if}
  {#if invalid > 0}<DisclosureMeta invalid={invalid} />{/if}
{/snippet}

<div class="editor">
  <a class="back" href="/library" use:link>
    <span class="back-icon"><Icon name="chevron" size={16} /></span>
    Games
  </a>

  {#if isNew}
    <PageHeader title="New app" subtitle={pair ? sharedDisplay : splitScreen
      ? 'Review the command before saving. This entry runs as administrator and uses Xbox One controllers.'
      : 'Give it a name and the command to run, then save.'} />
  {:else}
    <GameStudioHeader
      name={savedName || 'Unnamed app'}
      app={stageApp}
      src={coverPreview}
      launcher={launcherName}
      status={isRunning ? (status?.paused ? 'paused' : 'running') : null}
      facts={gameActivity(draft.saved, history)}
    >
      {#snippet actions()}
        {#if isRunning}
          <Button variant="danger" icon="power" busy={busy === 'close'} disabled={busy !== '' && busy !== 'close'} onclick={close}>
            Quit game
          </Button>
        {:else if linuxHost && draft.savedFlag('gamescope')}
          <span class="note">Start this game from a streaming device.</span>
        {:else if canPauseAndPlay(draft.saved, offer)}
          <Button variant="primary" icon="play" busy={busy === 'launch'} disabled={busy !== ''}
            onclick={() => offer && launch(offer)}>Pause and play</Button>
        {:else}
          <Button
            variant="primary"
            icon="play"
            busy={busy === 'launch'}
            disabled={running !== '' || busy !== ''}
            title={running ? `Quit ${running} first` : draft.changed ? 'Starts on this PC with the saved settings' : 'Starts on this PC (does not start a stream)'}
            onclick={() => launch()}
          >
            Launch on PC
          </Button>
        {/if}
        <Button icon="settings" expanded={streamOpen} controls="{uid}-settings" onclick={() => {
          streamOpen = !streamOpen;
          if (streamOpen) editOpen = false;
        }}>Stream settings</Button>
        <Button icon="edit" expanded={editOpen} controls="{uid}-edit" onclick={() => {
          editOpen = !editOpen;
          if (editOpen) streamOpen = false;
        }}>Edit game</Button>
      {/snippet}
    </GameStudioHeader>
    {#if savedName && !macHost}<RecentClips game={savedName} apps={[draft.saved]} />{/if}
  {/if}

  <form class="sections" tabindex="-1" bind:this={formEl} onsubmit={save} aria-label={isNew ? 'New app' : `Edit ${savedName}`}>
    <div class="fields-group" id="{uid}-edit" hidden={!isNew && !editOpen}>
    <div class="top">
      <Panel title={pair ? 'Two games on one TV' : 'General'} description={pair && !isNew ? sharedDisplay : undefined}>
        <div class="fields">
          <Field
            label="Name"
            id="{uid}-name"
            error={draft.nameMissing && (draft.changed || attemptedSave) ? 'Enter a name.' : undefined}
          >
            <input id="{uid}-name" class="input" autocomplete="off" required bind:value={draft.app.name} />
          </Field>
          {#if pair}
            {@const horizontal = pair.layout === 'side-by-side'}
            <Field label="Game layout" id="{uid}-layout">
              <select id="{uid}-layout" class="select" bind:value={pair.layout}>
                <option value="side-by-side">Side by side</option>
                <option value="top-bottom">Top and bottom</option>
              </select>
            </Field>
            {#each sides as side (side)}
              {@const id = `${uid}-${side}`}
              {@const label = side === 'first' ? (horizontal ? 'Left game' : 'Top game') : (horizontal ? 'Right game' : 'Bottom game')}
              {@const error = draft.changed || attemptedSave ? draft.pairErrors[side] : undefined}
              <Field {id} {label} {error}>
                <PathPicker kind="executable" value={pair[side]} onpick={(path) => (pair[side] = path)}>
                  <input {id} class="input mono" autocomplete="off" spellcheck="false" required
                    aria-invalid={!!error} aria-describedby={error ? `${id}-error` : undefined} bind:value={pair[side]} />
                </PathPicker>
              </Field>
            {/each}
            <p class="note">Choose each game’s own .exe file, not a launcher’s. Both games need resizable windows. Each must keep playing and respond to its own controller while the other window is active.</p>
            <p class="note">In Nightjar, choose Separate players. Assign a different controller in each game’s settings.</p>
          {:else}
          <Field
            label="Program or command"
            id="{uid}-cmd"
            hint={startedBy
              ? `Started by ${startedBy}. A command of your own replaces that.`
              : 'Browse for a program, or leave this empty to stream the Desktop.'}
          >
            <PathPicker kind="executable" value={draft.app.cmd} onpick={(path) => (draft.app.cmd = commandFor(path))}>
              <input
                id="{uid}-cmd"
                class="input mono"
                autocomplete="off"
                spellcheck="false"
                bind:value={draft.app.cmd}
              />
            </PathPicker>
          </Field>
          <details class="launch-options"><summary>More launch options</summary>
          <Field label="Working directory" id="{uid}-dir" hint="Empty uses the program’s folder.">
            <PathPicker
              kind="directory"
              value={draft.app['working-dir']}
              onpick={(path) => (draft.app['working-dir'] = path)}
            >
              <input
                id="{uid}-dir"
                class="input mono"
                autocomplete="off"
                spellcheck="false"
                bind:value={draft.app['working-dir']}
              />
            </PathPicker>
          </Field>
          <DetachedList id="{uid}-detached" bind:rows={draft.detached} />
          </details>
          {/if}
        </div>
      </Panel>

      <Panel id="cover" title="Cover">
        <CoverPicker {draft} bind:preview={coverPreview} />
      </Panel>
    </div>

    {#if windowsHost && !pair && draft.saved.uuid && editOpen && onsplit}
      <PlayTogether uuid={draft.saved.uuid} {draft} {onsplit} />
    {/if}

    {#if !isNew}
      <!-- What happens to the game itself sits in the page; the bar below is only for unsaved changes. -->
      <div class="game-actions">
        {#if position}
          <div class="order">
            <span class="num" role="status">{reordering ? 'Saving the library order…' : `${position.index + 1} of ${position.count} in the library`}</span>
            <Button size="sm" disabled={position.index === 0 || busy === 'move' || reordering} onclick={() => move(-1)}>
              Move earlier
            </Button>
            <Button
              size="sm"
              disabled={position.index >= position.count - 1 || busy === 'move' || reordering}
              onclick={() => move(1)}
            >
              Move later
            </Button>
          </div>
        {/if}
        <Button variant="danger" icon="trash" busy={busy === 'delete'} disabled={saving} onclick={remove}>
          Delete
        </Button>
      </div>
    {/if}

    </div>

    <div class="fields-group" id="{uid}-settings" hidden={!isNew && !streamOpen}>
    {#if !isNew}
      <p class="profile">{studioFacts(draft.saved).map(fact => fact.text).join(' · ')}</p>
    {#if windowsHost}
      <HdrDisplayCard app={draft.saved} edited={draft.changed} onchanged={() => onsaved(String(draft.saved.uuid), false)} />
    {/if}
    {/if}
    {#if !macHost}
    <Panel collapsible id="game-overrides" title="Custom for this game" description={overrides.label} bind:open={overridesOpen}>
      {#if overridesOpen || overridesVisited}
        <GameOverrides {draft} {overrides} {host} {hostError} {loadHost} />
      {/if}
    </Panel>
    {/if}
    <div class="more">
    {#if !macHost}
    <section class="more-group" aria-labelledby="{uid}-stream-group">
      <h2 class="group-heading" id="{uid}-stream-group">Stream &amp; display</h2>
      <div class="group-list">
        <Panel collapsible bind:open={displayOpen} title="Display" description={pair ? sharedDisplay : 'Virtual display, monitor choice and window capture for this app.'}>
          {#snippet facts()}{@render foldMeta(customized.display, displayProblems)}{/snippet}
          {#if linuxHost}
            <Field label="Run in a private Gamescope display" id="{uid}-gamescope"
              hint="Uses the device’s resolution and leaves the desktop free. Requires Gamescope with PipeWire and libei.">
              <select id="{uid}-gamescope" class="select"
                bind:value={() => draft.tristate('gamescope'), (value) => draft.setTristate('gamescope', value)}>
                <option value="">Use the device or host setting</option>
                <option value="on">Always</option>
                <option value="off">Never</option>
              </select>
            </Field>
          {/if}
          {#if !linuxHost || draft.tristate('gamescope') !== 'on'}
            <DisplaySettings {draft} />
          {:else}
            <p class="note">Use a direct game command. Close any running copy of its launcher on this PC first. The game and its display close together.</p>
          {/if}
        </Panel>

        <Panel collapsible title="Video and input" description="Color depth, frame pacing and input handling.">
          {#snippet facts()}{@render foldMeta(customized.video)}{/snippet}
          <VideoSettings {draft} />
        </Panel>

        <Panel collapsible bind:open={couchOpen} title="Sound and couch menu" description="Night mode, headphone surround and the couch menu for this app, in place of the host's.">
          {#snippet facts()}{@render foldMeta(customized.couch, couchProblems)}{/snippet}
          <CouchSettings {draft} />
        </Panel>

        <Panel collapsible bind:open={devicesOpen} title="Per device" description="This game’s settings on one device, such as 60 fps on the TV and 120 on a handheld.">
          {#snippet facts()}{@render foldMeta(customized.devices, devicesProblems)}{/snippet}
          <DeviceOverrides {draft} {host} {hostError} {loadHost} />
        </Panel>
      </div>
    </section>
    {/if}

    <section class="more-group" aria-labelledby="{uid}-advanced-group">
      <h2 class="group-heading" id="{uid}-advanced-group">Commands &amp; advanced</h2>
      <div class="group-list">
        <Panel collapsible bind:open={behaviorOpen} title="Behavior" description="How the game starts, keeps running and closes.">
          {#snippet facts()}{@render foldMeta(customized.behavior, behaviorProblems)}{/snippet}
          <div class="toggles">
            {#if !pair}
            {#if windowsHost || draft.flag('elevated')}
              {@render flag('elevated', 'Run as administrator', 'Grants administrator rights to this app and its detached commands.')}
            {/if}
            {#if !macHost}
            {@render flag(
              'auto-detach',
              'Keep streaming after launcher exits',
              'Keeps the stream open when a game launcher exits within 5 seconds after starting the game.',
            )}
            {/if}
            {@render flag(
              'wait-all',
              'Wait for all app processes',
              'Treats the app as running until every process it launched exits.',
            )}
            {/if}
            {#if !macHost}
            {@render flag(
              'allow-client-commands',
              'Run device connect and disconnect commands',
              'Runs each device’s connect and disconnect commands. Turning this off also hides PC commands from the stream menu while this app runs.',
            )}
            {@render flag(
              'exclude-global-state-cmd',
              'Skip global pause and resume commands',
              'Skips the host-wide pause and resume commands configured in Settings.',
            )}
            {#if !pair && (!linuxHost || draft.flag('background-stream'))}
            <div>
              {@render flag(
                'background-stream',
                'Stream in the background',
                'Play this game while someone uses the PC.',
                backgroundSwitchLocked(host, draft.savedFlag('background-stream'), draft.flag('background-stream')),
              )}
              <div class="background-hint">
                <BackgroundGameHint {host} again={loadHost} on={draft.flag('background-stream')} blocks="This game does not start while this is on" />
              </div>
            </div>
            {/if}
            {/if}
          </div>
          <div class="form-grid behaviour-numbers">
            {#if !macHost}
            <TristateField
              label="Quit game when everyone leaves" id="{uid}-terminate"
              bind:value={() => draft.tristate('terminate-on-pause'), (value) => draft.setTristate('terminate-on-pause', value)}
            >
              <p class="hint" id="{uid}-terminate-hint">
                On closes this game when the last device disconnects (unsaved progress may be lost). Off keeps it running to
                resume later. Host setting:
                <a href={APP_BEHAVIOR} use:link>Settings › Games</a>.
              </p>
            </TristateField>
            {/if}
            <NumberField
              {draft}
              key="exit-timeout"
              label="App shutdown timeout"
              hint="Seconds the app gets to exit cleanly before Rubylight forces it closed (0 to 300; 0 closes immediately). Empty uses the default in Settings › Games › App behavior."
              placeholder="Default"
              unit="s"
            />
          </div>
        </Panel>

        <Panel collapsible title="Preparation commands" description="Run before the app starts. Cleanup commands run after it closes.">
          {#snippet facts()}{@render foldMeta(customized.prep)}{/snippet}
          <div class="prep">
            <PrepCommands id="{uid}-prep" bind:rows={draft.prep} />
            <p class="note">
              Commands can use <code>$(SUNSHINE_APP_NAME)</code>, <code>$(SUNSHINE_CLIENT_WIDTH)</code>,
              <code>$(SUNSHINE_CLIENT_HEIGHT)</code>, <code>$(SUNSHINE_CLIENT_FPS)</code> and
              <code>$(SUNSHINE_CLIENT_HDR)</code>.
            </p>
            <Toggle
              label="Skip the global preparation commands"
              hint="The ones set in Settings."
              bind:checked={() => draft.flag('exclude-global-prep-cmd'),
              (value) => draft.setFlag('exclude-global-prep-cmd', value)}
            />
          </div>
        </Panel>

        {#if !macHost}
        <Panel
          collapsible
          bind:open={menuOpen}
          title="Stream menu commands"
          description="Commands devices can run on this PC from their stream menu or the couch menu while this app runs. Each undo runs when the app closes, if its command ran."
        >
          {#snippet facts()}{@render foldMeta(customized.menu, draft.menuError ? 1 : 0)}{/snippet}
          <div class="prep">
            <MenuCommands id="{uid}-menu" bind:rows={draft.menu} error={draft.menuError} />
            <p class="note">
              Only devices with the PC commands permission see them, after the PC commands set in Settings.
              Commands can use the same <code>$(SUNSHINE_…)</code> variables as preparation commands.
            </p>
            <Toggle
              label="Hide the PC commands from Settings"
              hint="While this app runs, devices see only its own commands."
              bind:checked={() => draft.flag('exclude-global-menu-cmd'),
              (value) => draft.setFlag('exclude-global-menu-cmd', value)}
            />
          </div>
        </Panel>
        {/if}

        {#if windowsHost}
        <Panel collapsible bind:open={radeonOpen} title="Graphics driver" description="Driver settings for this game, applied when it starts and put back when the session ends.">
          {#snippet facts()}{@render foldMeta(customized.radeon, draft.radeonError ? 1 : 0)}{/snippet}
          <RadeonSettings {draft} />
        </Panel>
        {/if}

        {#if !macHost}
        <Panel collapsible bind:open={filesOpen} title="Managed game files" description="Keys in the game’s own settings files, set for a stream and put back when the session ends.">
          {#snippet facts()}{@render foldMeta(customized.files, draft.filesError ? 1 : 0)}{/snippet}
          <GameFiles id="{uid}-files" bind:rows={draft.files} />
        </Panel>

        <Panel collapsible bind:open={settingsFilesOpen} title="Game settings per device" description="The game’s own settings files, kept for each device: a TV and a handheld each keep their resolution and quality.">
          {#snippet facts()}{@render foldMeta(customized.settingsFiles, settingsFilesProblems)}{/snippet}
          <GameSettingsFiles {draft} id="{uid}-settings-files" />
        </Panel>
        {/if}

        {#if windowsHost && !pair}
        <Panel collapsible bind:open={losslessOpen} title="Lossless Scaling" description="Upscaling and frame generation by Lossless Scaling while the app runs.">
          {#snippet facts()}{@render foldMeta(customized.lossless, losslessProblems)}{/snippet}
          <LosslessSettings {draft} />
        </Panel>
        {/if}

        {#if windowsHost && (session.metadata?.nvidia_enhancements?.component.nvidia_gpu || session.metadata?.nvidia_enhancements?.component.installed)}
          <Panel collapsible bind:open={rtxOpen} title="NVIDIA image enhancement" description="RTX HDR and RTX Video enhancement for this app’s streams.">
            {#snippet facts()}{@render foldMeta(customized.rtx, rtxProblems)}{/snippet}
            <RtxSettings {draft} offered={session.metadata.nvidia_enhancements} />
          </Panel>
        {/if}
      </div>
    </section>
    </div>

    </div>

    <p class="visually-hidden" role="status">{draft.changed ? 'This page has unsaved changes.' : ''}</p>
    <!-- Nothing to save, no bar: it floats over the page only while a change waits. A new app keeps it in place. -->
    {#if draft.changed || isNew}
      <footer class="bar" class:dirty={draft.changed}>
        <Button type="submit" variant="primary" busy={saving} disabled={!draft.changed || draft.invalid}>Save</Button>
        <Button disabled={!draft.changed || saving} onclick={discard}>Discard</Button>
        {#if draft.invalid && (draft.changed || !isNew || attemptedSave)}
          <span class="status problem" role="alert">{draft.problems.length} {draft.problems.length === 1 ? 'problem' : 'problems'} — <button type="button" class="review" onclick={reviewProblems}>Review</button></span>
        {:else if draft.changed}<span class="status muted">Unsaved changes</span>
        {:else if isNew}<span class="status muted">Enter a name to save.</span>{/if}
      </footer>
    {/if}
  </form>
</div>

<style>
  .launch-options > :global(.field), .launch-options > :global(.detached) { margin-top: var(--space-4); }
  .editor {
    display: grid;
    gap: var(--space-6);
    min-width: 0;
  }
  .back {
    justify-self: start;
    /* Close to the stage it belongs to. */
    margin-block: calc(var(--space-3) * -1) calc(var(--space-5) * -1);
    min-height: var(--control-height);
    display: inline-flex;
    align-items: center;
    gap: var(--space-1);
    font-size: var(--text-sm);
    color: var(--ink-2);
    text-decoration: none;
  }
  .back:hover {
    color: var(--ink);
  }
  .back-icon {
    display: inline-flex;
    /* The chevron's own stroke, not its box, starts at the page's edge. */
    margin-inline-start: calc(-1 * var(--space-1));
    transform: rotate(180deg);
  }
  .sections :global(#game-overrides > summary) { scroll-margin-block-start: calc(var(--bar-height) + var(--space-3)); }
  .profile { color: var(--ink-2); }
  .sections, .fields-group:not([hidden]) {
    display: grid;
    gap: var(--space-6);
    min-width: 0;
  }
  .sections:focus {
    outline: none;
  }
  .top {
    display: grid;
    grid-template-columns: minmax(0, 1fr) max(240px, 31%);
    gap: var(--space-6) var(--space-5);
  }
  /* Side by side, both surfaces end on one line. */
  .top > :global(.panel) {
    grid-template-rows: auto minmax(0, 1fr);
  }
  .more {
    display: grid;
    gap: var(--space-6);
    min-width: 0;
  }
  .more-group {
    display: grid;
    gap: var(--space-3);
    min-width: 0;
  }
  /* The folded sections are the rows of one surface. */
  .group-list {
    display: grid;
    min-width: 0;
    border-radius: var(--radius-lg);
    background: var(--panel);
    box-shadow: var(--edge), var(--shadow);
  }
  .group-list > :global(.disclosure.card) {
    border-radius: 0;
    background: none;
    box-shadow: none;
  }
  .group-list > :global(.disclosure.card + .disclosure.card) {
    border-top: 1px solid var(--line);
  }
  .group-list > :global(.disclosure.card:not(:first-child, :last-child) > summary) {
    border-radius: 0;
  }
  .group-list > :global(.disclosure.card:first-child:not(:last-child) > summary),
  .group-list > :global(.disclosure.card[open]:first-child > summary) {
    border-radius: var(--radius-lg) var(--radius-lg) 0 0;
  }
  .group-list > :global(.disclosure.card:last-child:not(:first-child, [open]) > summary) {
    border-radius: 0 0 var(--radius-lg) var(--radius-lg);
  }
  .own {
    color: var(--muted);
  }
  .fields {
    display: grid;
    gap: var(--space-4);
  }
  .toggles {
    display: grid;
    align-items: start;
    grid-template-columns: repeat(auto-fit, minmax(min(100%, 280px), 1fr));
    gap: var(--space-4) var(--space-5);
  }
  .background-hint {
    /* Align the link with the switch hint while keeping it outside the label. */
    margin-inline-start: calc(44px + var(--space-3));
  }
  .behaviour-numbers {
    margin-top: var(--space-5);
  }
  .prep {
    display: grid;
    gap: var(--space-4);
  }
  .hint {
    font-size: var(--text-xs);
    color: var(--muted);
    line-height: 1.45;
  }
  .note {
    font-size: var(--text-xs);
    color: var(--muted);
    line-height: 1.45;
  }
  .note code {
    color: var(--ink-2);
  }
  .game-actions {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2);
    flex-wrap: wrap;
  }
  .order {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-2);
    color: var(--muted);
  }
  .order span { margin-inline-end: var(--space-2); }
  /* A phone: where it stands on a line of its own, then the two moves side by side. */
  @media (max-width: 520px) {
    .game-actions { gap: var(--space-4); }
    .order { width: 100%; }
    .order span { flex-basis: 100%; margin: 0; }
    .order > :global(.button) { flex: 1; }
  }
  .bar {
    display: flex;
    align-items: center;
    gap: var(--space-2);
    flex-wrap: wrap;
    padding: var(--space-3) var(--space-4);
    box-shadow: var(--edge), var(--shadow);
    border-radius: var(--radius-lg);
    background: var(--panel);
  }
  .bar.dirty {
    position: sticky;
    bottom: calc(var(--dock-space, 0px) + var(--space-3));
    z-index: var(--z-bar);
    background: var(--panel-raised);
    box-shadow: var(--edge), var(--shadow-pop);
  }
  .status {
    font-size: var(--text-xs);
    margin-inline-start: var(--space-1);
  }
  .problem {
    color: var(--danger);
    font-weight: var(--weight-medium);
  }
  .review {
    border: 0;
    background: none;
    padding: 0;
    color: inherit;
    font: inherit;
    font-weight: var(--weight-semibold);
    text-decoration: underline;
    cursor: pointer;
  }
  @media (max-width: 900px) {
    .top {
      grid-template-columns: minmax(0, 1fr);
    }
  }
  @media (max-width: 520px) {
    .bar {
      padding: var(--space-3);
    }
    .bar.dirty {
      bottom: calc(var(--dock-space, 0px) + var(--space-2));
    }
  }
</style>
