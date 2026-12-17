<script lang="ts">
  // Standalone Browser Workstation (/work/): isolated from the admin console, /play/ and /guest/.
  // Uses explicit expiring authorization via /work/auth and signalling via /work/signal.
  import { onDestroy, onMount, tick } from 'svelte';
  import Dialog from '../components/Dialog.svelte';
  import WorkAudiencePanel from './WorkAudiencePanel.svelte';
  import WorkAuthCard from './WorkAuthCard.svelte';
  import WorkDiagnosticsCard from './WorkDiagnosticsCard.svelte';
  import WorkToolbar from './WorkToolbar.svelte';
  import { neutral } from '../lib/neutral';
  import { CursorController, overlayPosition } from '../lib/webrtc/cursor';
  import { CachedRect, exitPointerLock } from '../lib/webrtc/input';
  import { readStats, type Look, type StreamStats } from '../lib/webrtc/stats';
  import { createSurfaceInput } from '../lib/webrtc/surface-input';
  import { SignallingError } from '../lib/webrtc/signalling';
  import {
    authorizeWorkSession,
    buildWorkDiagnostics,
    checkWorkGrantExpiry,
    describeWorkEnding,
    detectBrowserCapabilities,
    effectiveWorkCapabilities,
    isInputReleaseShortcut,
    remainingApprovalSeconds,
    remainingGrantSeconds,
    workSignalUrl,
    WorkStream,
    type WorkAudienceMember,
    type WorkAuthGrant,
    type WorkAuthRequest,
    type WorkBrowserCapabilities,
    type WorkEnding,
    type WorkFileOffer,
    type WorkFileTransferUpdate,
    type WorkIndicators,
    type WorkPhase,
    type WorkRole,
    type WorkTheme,
  } from '../lib/webrtc/work';

  const BAR_HIDE_MS = 4000;
  const WAKE_BAND_PX = 64;
  const STATS_INTERVAL_MS = 1000;
  const THEME_KEY = 'rubylight.work.theme';

  let phase = $state<WorkPhase>('auth');
  let code = $state('');
  let deviceName = $state(defaultBrowserDeviceName());
  let requestedRole = $state<WorkRole>('controller');
  let authError = $state('');
  let authBusy = $state(false);
  let theme = $state<WorkTheme>(loadTheme());

  let grant = $state.raw<WorkAuthGrant | null>(null);
  let ending = $state.raw<WorkEnding | null>(null);
  let connectionState = $state('disconnected');
  let now = $state(Date.now());
  let notice = $state('');

  let muted = $state(false);
  let fullscreen = $state(false);
  let barVisible = $state(true);
  let barPinned = $state(false);
  let barHeld = false;
  let barTimer: ReturnType<typeof setTimeout> | undefined;
  let audienceOpen = $state(false);
  let diagnosticsOpen = $state(false);
  let paused = $state(false);

  let confirmDialog = $state<'restart' | 'end' | 'share-desktop' | null>(null);
  let pendingPresentationId = $state<string | null>(null);

  let indicators = $state<WorkIndicators>({
    microphoneActive: false,
    recordingActive: false,
    sharingDesktop: false,
    viewerCount: 0,
    inputCaptured: false,
  });

  let browserCaps = $state<WorkBrowserCapabilities>(detectBrowserCapabilities());
  let stats = $state.raw<StreamStats | null>(null);
  let statsLook: Look | null = null;
  let statsTimer: ReturnType<typeof setTimeout> | undefined;
  let clockTimer: ReturnType<typeof setInterval> | undefined;

  let video = $state<HTMLVideoElement>();
  let surface = $state<HTMLDivElement>();
  let stage = $state<HTMLElement>();
  let fileInput = $state<HTMLInputElement>();

  let stream: WorkStream | null = null;
  let connectController: AbortController | null = null;
  let pointerLocked = $state(false);
  let pointerLockPref = $state(false);
  let cursorCss = $state('');
  let overlayCursor = $state.raw<{ url: string; width: number; height: number; x: number; y: number } | null>(null);

  const videoRect = new CachedRect();
  const surfaceRect = new CachedRect();
  const stageRect = new CachedRect();

  const effectiveCaps = $derived(
    grant ? effectiveWorkCapabilities(grant.role, grant.permissions, browserCaps) : null,
  );
  const canControl = $derived(Boolean(effectiveCaps?.control));
  const remainingGrantSec = $derived(grant ? remainingGrantSeconds(grant, now) : 0);
  const approvalRemainingSec = $derived(grant ? remainingApprovalSeconds(grant, now) : null);
  const activeDisplay = $derived(
    grant?.displays.find((d) => d.id === grant?.activeDisplayId) ?? grant?.displays[0] ?? null,
  );
  const viewerCount = $derived(grant ? grant.audience.filter((m) => m.role === 'viewer').length : 0);
  const effectiveIndicators = $derived<WorkIndicators>({
    ...indicators,
    viewerCount,
  });
  const diagnosticItems = $derived(
    buildWorkDiagnostics(grant, browserCaps, effectiveCaps, connectionState, now),
  );

  const surfaceInput = createSurfaceInput({
    isActive: () => phase === 'streaming' && canControl && confirmDialog === null,
    getSurface: () => surface,
    getVideo: () => video,
    getStream: () => stream,
    getVideoRect: () => videoRect,
    getTargetSize: () => (activeDisplay ? { width: activeDisplay.width, height: activeDisplay.height } : null),
    getPointerLockPref: () => pointerLockPref,
    setPointerLockPref: (v) => (pointerLockPref = v),
    getPointerLocked: () => pointerLocked,
    setPointerLocked: (v) => {
      pointerLocked = v;
      indicators = { ...indicators, inputCaptured: v };
    },
    canLock: () => canControl && browserCaps.pointerLock,
    onUnlocked: () => wakeToolbar(),
    onEscape: () => releaseLocalInput(),
  });

  $effect(() => {
    videoRect.setElement(video);
    return () => videoRect.destroy();
  });
  $effect(() => {
    surfaceRect.setElement(surface);
    return () => surfaceRect.destroy();
  });
  $effect(() => {
    stageRect.setElement(stage);
    return () => stageRect.destroy();
  });

  function syncCursor(event?: Event) {
    if (event) {
      videoRect.invalidate();
      surfaceRect.invalidate();
      stageRect.invalidate();
    }
    cursorCss = cursor.css;
    const ov = cursor.overlay;
    if (!ov || !video || !surface) {
      overlayCursor = null;
      return;
    }
    const vRect = videoRect.read();
    const sRect = surfaceRect.read();
    if (!vRect || !sRect) {
      overlayCursor = null;
      return;
    }
    const size = { width: video.videoWidth, height: video.videoHeight };
    const pos = overlayPosition(
      ov.xNorm,
      ov.yNorm,
      { left: vRect.left - sRect.left, top: vRect.top - sRect.top, width: vRect.width, height: vRect.height },
      size,
      size,
    );
    overlayCursor = pos
      ? { url: ov.url, width: ov.width, height: ov.height, x: pos.x - ov.hotspotX, y: pos.y - ov.hotspotY }
      : null;
  }
  const cursor = new CursorController(syncCursor);

  function defaultBrowserDeviceName(): string {
    if (typeof navigator === 'undefined') return 'Browser Workstation';
    const ua = navigator.userAgent;
    const browser = /Edg\//.test(ua)
      ? 'Edge'
      : /Firefox\//.test(ua)
        ? 'Firefox'
        : /Chrome\//.test(ua)
          ? 'Chrome'
          : /Safari\//.test(ua)
            ? 'Safari'
            : 'Browser';
    const os = /Windows/.test(ua)
      ? 'Windows'
      : /Mac OS X/.test(ua)
        ? 'macOS'
        : /Linux/.test(ua)
          ? 'Linux'
          : '';
    return os ? `${browser} on ${os}` : `${browser} Workstation`;
  }

  function loadTheme(): WorkTheme {
    try {
      const saved = localStorage.getItem(THEME_KEY);
      if (saved === 'light' || saved === 'dark' || saved === 'system') return saved;
    } catch {
      // Site storage unavailable.
    }
    return 'system';
  }

  function applyTheme(next: WorkTheme) {
    theme = next;
    if (typeof document !== 'undefined') {
      document.documentElement.dataset.theme = next;
    }
    try {
      localStorage.setItem(THEME_KEY, next);
    } catch {
      // Ignore storage failures.
    }
  }

  function wakeToolbar() {
    barVisible = true;
    clearTimeout(barTimer);
    if (!barPinned) {
      barTimer = setTimeout(() => {
        if (!barHeld && !barPinned && !audienceOpen && !diagnosticsOpen) {
          barVisible = false;
        }
      }, BAR_HIDE_MS);
    }
  }

  function holdToolbar(held: boolean) {
    barHeld = held;
    if (held) {
      barVisible = true;
      clearTimeout(barTimer);
    } else {
      wakeToolbar();
    }
  }

  function releaseLocalInput() {
    stream?.releaseAll();
    surfaceInput.resetButtons();
    exitPointerLock();
    pointerLocked = false;
    pointerLockPref = false;
    indicators = { ...indicators, inputCaptured: false };
    surface?.blur();
    wakeToolbar();
    notice = 'Local keyboard and pointer released.';
  }

  function stopMediaAndTimers() {
    clearTimeout(statsTimer);
    statsTimer = undefined;
    statsLook = null;
    stats = null;
    cursor.reset();
    exitPointerLock();
    pointerLocked = false;
    pointerLockPref = false;
    indicators = {
      microphoneActive: false,
      recordingActive: false,
      sharingDesktop: false,
      viewerCount: 0,
      inputCaptured: false,
    };
    if (video) video.srcObject = null;
    paused = false;
    if (typeof document !== 'undefined' && document.fullscreenElement) {
      void document.exitFullscreen?.().catch(() => {});
    }
  }

  function startStatsPolling() {
    clearTimeout(statsTimer);
    statsLook = null;
    const sample = () => {
      if (!stream || phase !== 'streaming') return;
      const active = stream;
      void active.getStats().then((report) => {
        if (stream !== active || phase !== 'streaming') return;
        if (report) {
          const result = readStats(report, statsLook, performance.now());
          statsLook = result.look;
          stats = result.stats;
        }
        statsTimer = setTimeout(sample, STATS_INTERVAL_MS);
      });
    };
    statsTimer = setTimeout(sample, STATS_INTERVAL_MS);
  }

  async function handleAuthorize(request: WorkAuthRequest) {
    authError = '';
    authBusy = true;
    ending = null;
    notice = '';
    let issued: WorkAuthGrant;
    try {
      issued = await authorizeWorkSession(request);
    } catch (error) {
      authError = error instanceof Error ? error.message : String(error);
      phase = 'auth';
      authBusy = false;
      return;
    }
    authBusy = false;
    grant = issued;
    code = '';
    await attachWorkstation(issued);
  }

  function handleClipboardTextReceived(text: string) {
    if (!effectiveCaps?.clipboardRead) return;
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      void navigator.clipboard.writeText(text).then(
        () => {
          notice = 'Copied workstation clipboard text to local clipboard.';
        },
        () => {
          notice = 'Received workstation clipboard text, but browser blocked local clipboard write.';
        },
      );
    } else {
      notice = 'Received workstation clipboard text, but this browser cannot write to the local clipboard.';
    }
  }

  function handleHostFileOffer(offer: WorkFileOffer) {
    if (!effectiveCaps?.filesRead) return;
    const first = offer.files[0];
    const summary = offer.files.length === 1 && first ? `"${first.name}"` : `${offer.files.length} files`;
    notice = `Host offered ${summary} for workstation download.`;
  }

  function handleFileTransferUpdate(update: WorkFileTransferUpdate) {
    if (!effectiveCaps?.filesRead && !effectiveCaps?.filesWrite) return;
    const label = update.name ? `"${update.name}"` : 'file';
    switch (update.state) {
      case 'completed':
        notice = `Completed workstation transfer for ${label}.`;
        break;
      case 'rejected':
        notice = update.message || `Host rejected workstation transfer for ${label}.`;
        break;
      case 'failed':
        notice = update.message || `Workstation transfer failed for ${label}.`;
        break;
      case 'cancelled':
        notice = update.message || `Workstation transfer cancelled for ${label}.`;
        break;
      case 'accepted':
      case 'in_progress':
        if (update.bytesTransferred !== undefined && update.totalBytes && update.totalBytes > 0) {
          const pct = Math.min(100, Math.round((update.bytesTransferred / update.totalBytes) * 100));
          notice = `Transferring ${label} (${pct}%)…`;
        } else if (update.message) {
          notice = update.message;
        }
        break;
      case 'offered':
        if (update.message) notice = update.message;
        break;
    }
  }

  async function attachWorkstation(issued: WorkAuthGrant) {
    connectController?.abort('cancelled');
    const controller = new AbortController();
    connectController = controller;
    const waitingApproval = issued.approvalPending;
    phase = waitingApproval ? 'approving' : 'connecting';
    connectionState = waitingApproval ? 'approving' : 'connecting';
    try {
      const live = await WorkStream.connect(
        issued,
        {
          onMedia: (media) => {
            if (video) {
              video.srcObject = media;
              video.muted = muted || !effectiveCaps?.playback;
              video.play().catch(() => {
                paused = true;
              });
            }
          },
          onStateChange: (state) => {
            connectionState = state;
          },
          onApproved: (patch) => {
            if (connectController !== controller || controller.signal.aborted) return;
            if (grant) grant = { ...grant, ...patch };
            if (phase === 'approving') {
              phase = 'connecting';
              connectionState = 'connecting';
            }
          },
          onGrantUpdated: (patch) => {
            if (grant) grant = { ...grant, ...patch };
          },
          onAudienceUpdated: (audience: WorkAudienceMember[]) => {
            if (grant) grant = { ...grant, audience };
          },
          onIndicatorsUpdated: (patch) => {
            indicators = { ...indicators, ...patch };
          },
          onCursor: (data) => cursor.apply(data),
          onClipboardText: (text) => handleClipboardTextReceived(text),
          onFileOffer: (offer) => handleHostFileOffer(offer),
          onFileTransferUpdate: (update) => handleFileTransferUpdate(update),
          onEnded: (why) => {
            stream = null;
            stopMediaAndTimers();
            grant = null;
            ending = why;
            connectionState = 'disconnected';
            phase = why.workstationPreserved ? 'disconnected' : 'ended';
          },
        },
        workSignalUrl(location),
        { signal: controller.signal },
      );
      if (connectController !== controller || controller.signal.aborted) {
        live.teardown();
        return;
      }
      connectController = null;
      stream = live;
      connectionState = 'connected';
      phase = 'streaming';
      wakeToolbar();
      startStatsPolling();
      await tick();
      if (canControl) surface?.focus();
    } catch (error) {
      if (connectController === controller) {
        connectController = null;
      }
      if (controller.signal.aborted) {
        return;
      }
      const wasApproving = phase === 'approving';
      stopMediaAndTimers();
      stream = null;
      const errCode = error instanceof SignallingError ? error.code : 'connection-lost';
      const errMsg = error instanceof Error ? error.message : String(error);
      const resolvedEnding = describeWorkEnding(errCode, errMsg);
      grant = null;
      if (wasApproving && (errCode === 'approval-expired' || errCode === 'expired-grant')) {
        ending = null;
        authError = `${resolvedEnding.message} ${resolvedEnding.recoveryStep}`;
        connectionState = 'disconnected';
        phase = 'auth';
      } else {
        ending = resolvedEnding;
        connectionState = 'failed';
        phase = resolvedEnding.workstationPreserved ? 'disconnected' : 'ended';
      }
    }
  }

  function handleCancelConnect() {
    connectController?.abort('cancelled');
    connectController = null;
    stream?.teardown();
    stream = null;
    stopMediaAndTimers();
    grant = null;
    ending = null;
    authError = '';
    phase = 'auth';
    connectionState = 'disconnected';
  }

  function handleDisconnect() {
    stream?.disconnect();
    stream = null;
    stopMediaAndTimers();
    grant = null;
    confirmDialog = null;
    audienceOpen = false;
    diagnosticsOpen = false;
    connectionState = 'disconnected';
    ending = describeWorkEnding('disconnected');
    phase = 'disconnected';
  }

  function handleConfirmRestart() {
    confirmDialog = null;
    stream?.restartWorkstation();
    stream = null;
    stopMediaAndTimers();
    grant = null;
    audienceOpen = false;
    diagnosticsOpen = false;
    connectionState = 'disconnected';
    ending = describeWorkEnding('workstation-restarting');
    phase = 'ended';
  }

  function handleConfirmEnd() {
    confirmDialog = null;
    stream?.endWorkstation();
    stream = null;
    stopMediaAndTimers();
    grant = null;
    audienceOpen = false;
    diagnosticsOpen = false;
    connectionState = 'disconnected';
    ending = describeWorkEnding('workstation-ended');
    phase = 'ended';
  }

  function handleSwitchDisplay(displayId: string) {
    if (!grant) return;
    grant = { ...grant, activeDisplayId: displayId };
    stream?.switchDisplay(displayId);
  }

  function handleSwitchPresentation(presentationId: string) {
    if (!grant) return;
    const target = grant.presentations.find((p) => p.id === presentationId);
    if (target?.kind === 'desktop' && viewerCount > 0 && !indicators.sharingDesktop) {
      pendingPresentationId = presentationId;
      confirmDialog = 'share-desktop';
      return;
    }
    commitPresentation(presentationId, target?.kind === 'desktop');
  }

  function commitPresentation(presentationId: string, isDesktop: boolean) {
    if (!grant) return;
    grant = { ...grant, activePresentationId: presentationId };
    indicators = { ...indicators, sharingDesktop: isDesktop };
    stream?.switchPresentation(presentationId);
  }

  function handleToggleMute() {
    if (!effectiveCaps?.playback) return;
    muted = !muted;
    if (video) video.muted = muted;
  }

  function handleToggleMic() {
    if (!effectiveCaps?.microphone) return;
    const next = !indicators.microphoneActive;
    indicators = { ...indicators, microphoneActive: next };
    stream?.setMicrophoneEnabled(next);
  }

  async function handleClipboardPaste() {
    if (!effectiveCaps?.clipboardWrite || !navigator.clipboard?.readText) return;
    try {
      const text = await navigator.clipboard.readText();
      stream?.sendClipboardText(text);
      notice = 'Sent clipboard text to the workstation.';
    } catch {
      notice = 'Browser blocked clipboard read permission.';
    }
  }

  function handleClipboardCopy() {
    if (!effectiveCaps?.clipboardRead) return;
    stream?.requestClipboardText();
    notice = 'Requested clipboard from the workstation.';
  }

  function handleFileTransfer() {
    if (!effectiveCaps?.filesWrite && !effectiveCaps?.filesRead) return;
    if (!effectiveCaps?.filesWrite) {
      notice = 'This session only grants host-to-browser file downloads; uploads are not granted.';
      return;
    }
    fileInput?.click();
  }

  async function handleFileSelected(event: Event & { currentTarget: HTMLInputElement }) {
    const input = event.currentTarget;
    const file = input.files?.[0];
    input.value = '';
    if (!file) return;
    if (!effectiveCaps?.filesWrite || !stream) {
      notice = 'File uploads are not granted for this workstation session.';
      return;
    }
    const displayName = neutral(file.name);
    notice = `Sending "${displayName}" to the workstation…`;
    try {
      const result = await stream.sendFile(file, (progress) => {
        if (progress.totalBytes && progress.totalBytes > 0) {
          const pct = Math.min(100, Math.round(((progress.bytesTransferred ?? 0) / progress.totalBytes) * 100));
          notice = `Sending "${displayName}" (${pct}%)…`;
        }
      });
      const chunkLabel = result.totalChunks === 1 ? 'chunk' : 'chunks';
      notice = `Sent "${neutral(result.name)}" (${result.totalChunks} ${chunkLabel}) for host verification.`;
    } catch (error) {
      const msg = error instanceof Error ? error.message : String(error);
      notice = `Could not send "${displayName}": ${neutral(msg)}`;
    }
  }

  function handleHandoff() {
    if (!effectiveCaps?.handoff) return;
    stream?.requestHandoff();
    notice =
      grant?.role === 'controller'
        ? 'Released workstation control for handoff to another authorized device.'
        : 'Requested controller handoff (Continue here).';
  }

  function handleToggleFullscreen() {
    if (!browserCaps.fullscreen) return;
    if (document.fullscreenElement) {
      void document.exitFullscreen?.().catch(() => {});
    } else {
      void stage?.requestFullscreen?.().catch(() => {});
    }
  }

  function onGlobalKeyDown(event: KeyboardEvent) {
    if (phase === 'streaming' && isInputReleaseShortcut(event)) {
      event.preventDefault();
      event.stopPropagation();
      releaseLocalInput();
    }
  }

  function onSurfaceKey(event: KeyboardEvent, down: boolean) {
    if (down && isInputReleaseShortcut(event)) {
      event.preventDefault();
      releaseLocalInput();
      return;
    }
    surfaceInput.key(event, down);
  }

  function onStagePointerMove(event: PointerEvent) {
    if (phase !== 'streaming') return;
    const top = stageRect.read()?.top ?? 0;
    if (event.clientY - top <= WAKE_BAND_PX) {
      wakeToolbar();
    }
  }

  $effect(() => {
    const expiryCode = checkWorkGrantExpiry(phase, grant, now);
    if (!expiryCode) return;
    const wasApproving = phase === 'approving';
    connectController?.abort(expiryCode);
    connectController = null;
    if (stream) {
      stream.disconnect();
      stream = null;
    }
    stopMediaAndTimers();
    grant = null;
    connectionState = 'disconnected';
    const expiryEnding = describeWorkEnding(expiryCode);
    if (wasApproving) {
      ending = null;
      authError = `${expiryEnding.message} ${expiryEnding.recoveryStep}`;
      phase = 'auth';
    } else {
      ending = expiryEnding;
      phase = 'disconnected';
    }
  });

  onMount(() => {
    applyTheme(theme);
    browserCaps = detectBrowserCapabilities();
    const onFsChange = () => {
      fullscreen = Boolean(document.fullscreenElement);
    };
    const onPointerLockChange = () => surfaceInput.syncPointerLock();
    const onResize = () => syncCursor(new Event('resize'));
    document.addEventListener('fullscreenchange', onFsChange);
    document.addEventListener('pointerlockchange', onPointerLockChange);
    window.addEventListener('keydown', onGlobalKeyDown, true);
    window.addEventListener('resize', onResize);

    clockTimer = setInterval(() => (now = Date.now()), 1000);

    return () => {
      document.removeEventListener('fullscreenchange', onFsChange);
      document.removeEventListener('pointerlockchange', onPointerLockChange);
      window.removeEventListener('keydown', onGlobalKeyDown, true);
      window.removeEventListener('resize', onResize);
      clearInterval(clockTimer);
    };
  });

  onDestroy(() => {
    clearTimeout(barTimer);
    clearTimeout(statsTimer);
    clearInterval(clockTimer);
    connectController?.abort('cancelled');
    connectController = null;
    stream?.teardown();
    stream = null;
  });
</script>

<main class="work-root" class:streaming={phase === 'streaming'}>
  {#if phase !== 'streaming'}
    <div class="auth-stage">
      <WorkAuthCard
        {phase}
        bind:code
        bind:deviceName
        bind:requestedRole
        {theme}
        error={authError}
        {ending}
        {approvalRemainingSec}
        hostName={grant?.hostName ?? ''}
        busy={authBusy}
        onsubmit={handleAuthorize}
        oncancel={handleCancelConnect}
        onretry={() => {
          ending = null;
          authError = '';
          phase = 'auth';
        }}
        onthemechange={applyTheme}
        onopendiagnostics={() => (diagnosticsOpen = !diagnosticsOpen)}
      />

      {#if diagnosticsOpen}
        <WorkDiagnosticsCard
          items={diagnosticItems}
          {stats}
          onclose={() => (diagnosticsOpen = false)}
        />
      {/if}
    </div>
  {:else if grant && effectiveCaps}
    <section
      class="stream-stage"
      bind:this={stage}
      aria-label="Browser workstation surface"
      onpointermove={onStagePointerMove}
    >
      <WorkToolbar
        visible={barVisible}
        pinned={barPinned}
        hostName={grant.hostName}
        role={grant.role}
        generation={grant.generation}
        {remainingGrantSec}
        capabilities={effectiveCaps}
        indicators={effectiveIndicators}
        displays={grant.displays}
        activeDisplayId={grant.activeDisplayId}
        presentations={grant.presentations}
        activePresentationId={grant.activePresentationId}
        {muted}
        {fullscreen}
        canFullscreen={browserCaps.fullscreen}
        {theme}
        {audienceOpen}
        {diagnosticsOpen}
        onhold={holdToolbar}
        onreleaseinput={releaseLocalInput}
        onswitchdisplay={handleSwitchDisplay}
        onswitchpresentation={handleSwitchPresentation}
        ontogglemute={handleToggleMute}
        ontogglemic={handleToggleMic}
        onclipboardpaste={handleClipboardPaste}
        onclipboardcopy={handleClipboardCopy}
        onfiletransfer={handleFileTransfer}
        onhandoff={handleHandoff}
        ontoggleaudience={() => {
          audienceOpen = !audienceOpen;
          if (audienceOpen) diagnosticsOpen = false;
          wakeToolbar();
        }}
        ontogglediagnostics={() => {
          diagnosticsOpen = !diagnosticsOpen;
          if (diagnosticsOpen) audienceOpen = false;
          wakeToolbar();
        }}
        ontogglefullscreen={handleToggleFullscreen}
        ontogglepin={() => {
          barPinned = !barPinned;
          wakeToolbar();
        }}
        onthemechange={applyTheme}
        ondisconnect={handleDisconnect}
        onrestart={() => {
          releaseLocalInput();
          confirmDialog = 'restart';
        }}
        onend={() => {
          releaseLocalInput();
          confirmDialog = 'end';
        }}
      />

      {#if !barVisible && !barPinned}
        <button
          type="button"
          class="wake-handle"
          aria-label="Show workstation controls"
          onclick={wakeToolbar}
        >
          Workstation controls
        </button>
      {/if}

      {#if notice}
        <div class="live-notice" role="status">
          <span>{notice}</span>
          <button type="button" class="notice-close" aria-label="Dismiss notice" onclick={() => (notice = '')}>
            Dismiss
          </button>
        </div>
      {/if}

      <!-- svelte-ignore a11y_no_noninteractive_tabindex -->
      <!-- svelte-ignore a11y_no_noninteractive_element_interactions -->
      <div
        class="video-surface"
        bind:this={surface}
        role="application"
        aria-label={canControl ? 'Interactive workstation display' : 'View-only workstation display'}
        tabindex="0"
        style:cursor={cursorCss || undefined}
        onkeydown={(e) => onSurfaceKey(e, true)}
        onkeyup={(e) => onSurfaceKey(e, false)}
        onpointerdown={(e) => surfaceInput.pointer(e)}
        onpointermove={(e) => surfaceInput.pointer(e)}
        onpointerup={(e) => surfaceInput.pointer(e)}
        onwheel={(e) => surfaceInput.wheel(e)}
        oncontextmenu={(e) => {
          if (canControl) e.preventDefault();
        }}
      >
        <!-- svelte-ignore a11y_media_has_caption -->
        <video bind:this={video} autoplay playsinline></video>
        {#if overlayCursor}
          <img
            class="cursor-overlay"
            src={overlayCursor.url}
            alt=""
            width={overlayCursor.width}
            height={overlayCursor.height}
            style:transform={`translate(${overlayCursor.x}px, ${overlayCursor.y}px)`}
          />
        {/if}
        {#if paused}
          <button
            type="button"
            class="resume-play"
            onclick={() => {
              paused = false;
              void video?.play().catch(() => {
                paused = true;
              });
            }}
          >
            Click to start workstation video
          </button>
        {/if}
      </div>

      {#if audienceOpen || diagnosticsOpen}
        <div class="drawer-stack">
          {#if audienceOpen}
            <WorkAudiencePanel
              audience={grant.audience}
              canManage={effectiveCaps.manageAudience}
              sharingDesktop={effectiveIndicators.sharingDesktop}
              onremove={(member) => stream?.removeViewer(member.id)}
              onrevoke={(member) => stream?.revokeViewer(member.id)}
              onclose={() => (audienceOpen = false)}
            />
          {/if}
          {#if diagnosticsOpen}
            <WorkDiagnosticsCard
              items={diagnosticItems}
              {stats}
              onclose={() => (diagnosticsOpen = false)}
              onreleaseinput={releaseLocalInput}
              onreauthorize={handleDisconnect}
            />
          {/if}
        </div>
      {/if}

      <input
        bind:this={fileInput}
        class="visually-hidden"
        type="file"
        aria-label="Choose file for workstation transfer"
        onchange={handleFileSelected}
      />
    </section>
  {/if}
</main>

<Dialog
  open={confirmDialog === 'restart'}
  title="Restart workstation?"
  description="Restarts only the workstation session and its worker. This never reboots the PC or disturbs local games on the physical desktop."
  onclose={() => (confirmDialog = null)}
>
  <div class="confirm-content">
    {#if grant && grant.affectedApps.length > 0}
      <p>The following workstation applications will stop:</p>
      <ul>
        {#each grant.affectedApps as app, index (`${index}-${app}`)}
          <li>{app}</li>
        {/each}
      </ul>
    {:else}
      <p>All applications currently running inside the workstation will stop. Save open documents before continuing.</p>
    {/if}
  </div>
  {#snippet actions()}
    <button type="button" class="dialog-btn" onclick={() => (confirmDialog = null)}>Cancel</button>
    <button type="button" class="dialog-btn primary" onclick={handleConfirmRestart}>Restart workstation</button>
  {/snippet}
</Dialog>

<Dialog
  open={confirmDialog === 'end'}
  title="End workstation session?"
  description="Signs out the workstation session and closes every running workstation application. Any unsaved documents will be lost."
  onclose={() => (confirmDialog = null)}
>
  <div class="confirm-content">
    {#if grant && grant.affectedApps.length > 0}
      <p>Applications that will close:</p>
      <ul>
        {#each grant.affectedApps as app, index (`${index}-${app}`)}
          <li>{app}</li>
        {/each}
      </ul>
    {/if}
    <p>Choose Disconnect instead if you want to leave your work running in the background.</p>
  </div>
  {#snippet actions()}
    <button type="button" class="dialog-btn" onclick={() => (confirmDialog = null)}>Cancel</button>
    <button type="button" class="dialog-btn danger" onclick={handleConfirmEnd}>End workstation</button>
  {/snippet}
</Dialog>

<Dialog
  open={confirmDialog === 'share-desktop'}
  title="Share full workstation desktop with viewers?"
  description="Viewers are currently attached. Switching from individual applications to the full desktop exposes everything open on the workstation desktop (sensitive system prompts remain suppressed)."
  onclose={() => {
    confirmDialog = null;
    pendingPresentationId = null;
  }}
>
  {#snippet actions()}
    <button
      type="button"
      class="dialog-btn"
      onclick={() => {
        confirmDialog = null;
        pendingPresentationId = null;
      }}
    >
      Cancel
    </button>
    <button
      type="button"
      class="dialog-btn primary"
      onclick={() => {
        const nextId = pendingPresentationId;
        confirmDialog = null;
        pendingPresentationId = null;
        if (nextId) commitPresentation(nextId, true);
      }}
    >
      Share full desktop
    </button>
  {/snippet}
</Dialog>

<style>
  .work-root {
    min-height: 100dvh;
    background: var(--bg);
    color: var(--ink);
  }
  .auth-stage {
    min-height: 100dvh;
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: center;
    gap: var(--space-5);
    padding: var(--space-5);
  }
  .stream-stage {
    position: relative;
    width: 100vw;
    height: 100dvh;
    overflow: hidden;
    background: var(--media-black);
  }
  .video-surface {
    position: relative;
    width: 100%;
    height: 100%;
    display: grid;
    place-items: center;
    outline: none;
  }
  .video-surface:focus-visible {
    box-shadow: var(--ring-media-focus);
  }
  video {
    width: 100%;
    height: 100%;
    object-fit: contain;
    background: var(--media-black);
  }
  .cursor-overlay {
    position: absolute;
    top: 0;
    left: 0;
    pointer-events: none;
    z-index: var(--z-raised);
  }
  .wake-handle {
    position: fixed;
    top: 0;
    left: 50%;
    transform: translateX(-50%);
    z-index: var(--z-dock);
    min-height: var(--control-height);
    padding: var(--space-1-5) var(--space-4);
    border: 1px solid var(--line-strong);
    border-top: 0;
    border-radius: 0 0 var(--radius) var(--radius);
    background: var(--panel);
    color: var(--ink);
    font-size: var(--text-xs);
    font-weight: var(--weight-semibold);
    cursor: pointer;
    box-shadow: var(--shadow);
  }
  .wake-handle:hover {
    background: var(--panel-raised);
  }
  .live-notice {
    position: fixed;
    bottom: var(--space-4);
    left: 50%;
    transform: translateX(-50%);
    z-index: var(--z-toast);
    display: flex;
    align-items: center;
    gap: var(--space-3);
    padding: var(--space-2) var(--space-4);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius);
    background: var(--panel);
    color: var(--ink);
    font-size: var(--text-sm);
    box-shadow: var(--shadow-raised);
  }
  .notice-close {
    min-height: var(--control-height);
    padding: var(--space-1) var(--space-2);
    border: 1px solid var(--line);
    border-radius: var(--radius-sm);
    background: var(--sunken);
    color: var(--ink);
    font-size: var(--text-xs);
    cursor: pointer;
  }
  .drawer-stack {
    position: fixed;
    top: calc(var(--bar-height) + var(--space-3));
    inset-inline-end: var(--space-4);
    z-index: var(--z-overlay);
    display: grid;
    gap: var(--space-3);
    max-width: calc(100vw - var(--space-6));
  }
  .resume-play {
    position: absolute;
    z-index: var(--z-sticky);
    min-height: var(--control-height);
    padding: var(--space-3) var(--space-5);
    border: 1px solid var(--accent);
    border-radius: var(--radius);
    background: var(--accent);
    color: var(--accent-ink);
    font-size: var(--text-sm);
    font-weight: var(--weight-semibold);
    cursor: pointer;
  }
  .confirm-content {
    display: grid;
    gap: var(--space-2);
    font-size: var(--text-sm);
    color: var(--ink-2);
  }
  .confirm-content ul {
    margin: 0;
    padding-inline-start: var(--space-5);
    display: grid;
    gap: var(--space-1);
    color: var(--ink);
  }
  .dialog-btn {
    min-height: var(--control-height);
    padding: var(--space-2) var(--space-4);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius);
    background: var(--panel);
    color: var(--ink);
    font-size: var(--text-sm);
    font-weight: var(--weight-medium);
    cursor: pointer;
  }
  .dialog-btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-ink);
  }
  .dialog-btn.danger {
    border-color: var(--danger-line);
    color: var(--danger);
  }
  .dialog-btn.danger:hover {
    background: var(--danger-soft);
    border-color: var(--danger);
  }
</style>
