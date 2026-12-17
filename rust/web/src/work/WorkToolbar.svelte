<script lang="ts">
  import Badge from '../components/Badge.svelte';
  import Icon from '../components/Icon.svelte';
  import {
    INPUT_RELEASE_SHORTCUT_LABEL,
    formatRemainingGrant,
    type EffectiveWorkCapabilities,
    type WorkDisplayTarget,
    type WorkIndicators,
    type WorkPresentationTarget,
    type WorkRole,
    type WorkTheme,
  } from '../lib/webrtc/work';

  let {
    visible = true,
    pinned = false,
    hostName,
    role,
    generation,
    remainingGrantSec,
    capabilities,
    indicators,
    displays = [],
    activeDisplayId = null,
    presentations = [],
    activePresentationId = null,
    muted = false,
    fullscreen = false,
    canFullscreen = false,
    theme = 'system',
    audienceOpen = false,
    diagnosticsOpen = false,
    onhold,
    onreleaseinput,
    onswitchdisplay,
    onswitchpresentation,
    ontogglemute,
    ontogglemic,
    onclipboardpaste,
    onclipboardcopy,
    onfiletransfer,
    onhandoff,
    ontoggleaudience,
    ontogglediagnostics,
    ontogglefullscreen,
    ontogglepin,
    onthemechange,
    ondisconnect,
    onrestart,
    onend,
  }: {
    visible?: boolean;
    pinned?: boolean;
    hostName: string;
    role: WorkRole;
    generation: number;
    remainingGrantSec: number;
    capabilities: EffectiveWorkCapabilities;
    indicators: WorkIndicators;
    displays?: WorkDisplayTarget[];
    activeDisplayId?: string | null;
    presentations?: WorkPresentationTarget[];
    activePresentationId?: string | null;
    muted?: boolean;
    fullscreen?: boolean;
    canFullscreen?: boolean;
    theme?: WorkTheme;
    audienceOpen?: boolean;
    diagnosticsOpen?: boolean;
    onhold?: (held: boolean) => void;
    onreleaseinput: () => void;
    onswitchdisplay: (displayId: string) => void;
    onswitchpresentation: (presentationId: string) => void;
    ontogglemute: () => void;
    ontogglemic: () => void;
    onclipboardpaste: () => void;
    onclipboardcopy: () => void;
    onfiletransfer: () => void;
    onhandoff: () => void;
    ontoggleaudience: () => void;
    ontogglediagnostics: () => void;
    ontogglefullscreen: () => void;
    ontogglepin: () => void;
    onthemechange: (next: WorkTheme) => void;
    ondisconnect: () => void;
    onrestart: () => void;
    onend: () => void;
  } = $props();

  const idPrefix = $props.id();
  const displaySelectId = `${idPrefix}-display`;
  const presSelectId = `${idPrefix}-pres`;
  const nearExpiry = $derived(remainingGrantSec > 0 && remainingGrantSec <= 180);
  const canClipboard = $derived(capabilities.clipboardRead || capabilities.clipboardWrite);
  const canFiles = $derived(capabilities.filesRead || capabilities.filesWrite);
  const showHandoff = $derived(capabilities.handoff);
  const handoffLabel = $derived(role === 'controller' ? 'Hand off control' : 'Continue here');

  function cycleTheme() {
    const next: WorkTheme = theme === 'system' ? 'light' : theme === 'light' ? 'dark' : 'system';
    onthemechange(next);
  }
</script>

<div
  class="toolbar-shell"
  class:hidden={!visible && !pinned}
  role="toolbar"
  tabindex="-1"
  aria-label="Workstation controls"
  onpointerenter={() => onhold?.(true)}
  onpointerleave={() => onhold?.(false)}
  onfocusin={() => onhold?.(true)}
  onfocusout={() => onhold?.(false)}
>
  <div class="group identity">
    <span class="host-name"><bdi>{hostName}</bdi></span>
    <Badge tone={role === 'controller' ? 'accent' : 'neutral'}>
      {role === 'controller' ? 'Controller' : 'View only'}
    </Badge>
    <Badge tone="neutral">Gen {generation}</Badge>
    {#if indicators.recordingActive}
      <Badge tone="danger">Recording</Badge>
    {/if}
    {#if indicators.microphoneActive}
      <Badge tone="warn">Mic live</Badge>
    {/if}
    {#if indicators.sharingDesktop}
      <Badge tone="warn">Sharing desktop</Badge>
    {/if}
    {#if indicators.viewerCount > 0}
      <Badge tone="accent">
        {indicators.viewerCount} {indicators.viewerCount === 1 ? 'viewer' : 'viewers'}
      </Badge>
    {/if}
    {#if nearExpiry}
      <Badge tone="warn">{formatRemainingGrant(remainingGrantSec)}</Badge>
    {/if}
  </div>

  <div class="group controls">
    <button
      type="button"
      class="tool-btn accent-outline"
      title={`Release local keyboard and pointer (${INPUT_RELEASE_SHORTCUT_LABEL})`}
      onclick={onreleaseinput}
    >
      <Icon name="lock" size={16} />
      <span>Release input</span>
      <kbd>{INPUT_RELEASE_SHORTCUT_LABEL}</kbd>
    </button>

    {#if displays.length > 0 && role === 'controller'}
      <label class="visually-hidden" for={displaySelectId}>Workstation display</label>
      <select
        id={displaySelectId}
        class="tool-select"
        aria-label="Workstation display"
        value={activeDisplayId ?? displays[0]?.id ?? ''}
        onchange={(e) => onswitchdisplay(e.currentTarget.value)}
      >
        {#each displays as d (d.id)}
          <option value={d.id}>{d.label} ({d.width}×{d.height})</option>
        {/each}
      </select>
    {/if}

    {#if presentations.length > 0 && role === 'controller'}
      <label class="visually-hidden" for={presSelectId}>Presentation mode</label>
      <select
        id={presSelectId}
        class="tool-select"
        aria-label="Presentation mode"
        value={activePresentationId ?? presentations[0]?.id ?? ''}
        onchange={(e) => onswitchpresentation(e.currentTarget.value)}
      >
        {#each presentations as p (p.id)}
          <option value={p.id}>{p.label}</option>
        {/each}
      </select>
    {/if}

    {#if capabilities.playback}
      <button
        type="button"
        class="tool-btn"
        aria-pressed={muted}
        title={muted ? 'Unmute workstation audio' : 'Mute workstation audio'}
        onclick={ontogglemute}
      >
        <Icon name={muted ? 'mute' : 'sound'} size={16} />
        <span>{muted ? 'Muted' : 'Audio'}</span>
      </button>
    {/if}

    {#if capabilities.microphone}
      <button
        type="button"
        class="tool-btn"
        class:active={indicators.microphoneActive}
        aria-pressed={indicators.microphoneActive}
        onclick={ontogglemic}
      >
        <Icon name="record" size={16} />
        <span>{indicators.microphoneActive ? 'Stop mic' : 'Microphone'}</span>
      </button>
    {/if}

    {#if canClipboard}
      {#if capabilities.clipboardWrite}
        <button type="button" class="tool-btn" onclick={onclipboardpaste} title="Send local clipboard text to workstation">
          <Icon name="copy" size={16} />
          <span>Paste to Work</span>
        </button>
      {/if}
      {#if capabilities.clipboardRead}
        <button type="button" class="tool-btn" onclick={onclipboardcopy} title="Read workstation clipboard">
          <Icon name="copy" size={16} />
          <span>Get clipboard</span>
        </button>
      {/if}
    {/if}

    {#if canFiles}
      <button type="button" class="tool-btn" onclick={onfiletransfer} title="Transfer granted files">
        <Icon name="upload" size={16} />
        <span>Files</span>
      </button>
    {/if}

    {#if showHandoff}
      <button type="button" class="tool-btn primary" onclick={onhandoff}>
        <Icon name="monitor" size={16} />
        <span>{handoffLabel}</span>
      </button>
    {/if}

    <button
      type="button"
      class="tool-btn"
      class:active={audienceOpen}
      aria-pressed={audienceOpen}
      onclick={ontoggleaudience}
    >
      <Icon name="devices" size={16} />
      <span>Audience</span>
    </button>

    <button
      type="button"
      class="tool-btn"
      class:active={diagnosticsOpen}
      aria-pressed={diagnosticsOpen}
      onclick={ontogglediagnostics}
    >
      <Icon name="stats" size={16} />
      <span>Diagnostics</span>
    </button>

    {#if canFullscreen}
      <button type="button" class="tool-btn" aria-pressed={fullscreen} onclick={ontogglefullscreen}>
        <Icon name="fullscreen" size={16} />
        <span>{fullscreen ? 'Exit full screen' : 'Full screen'}</span>
      </button>
    {/if}

    <button type="button" class="tool-btn" aria-pressed={pinned} onclick={ontogglepin} title="Keep toolbar visible">
      <span>{pinned ? 'Pinned' : 'Auto-hide'}</span>
    </button>

    <button type="button" class="tool-btn" onclick={cycleTheme} title="Switch light or dark theme">
      <Icon name={theme === 'light' ? 'sun' : 'moon'} size={16} />
      <span class="visually-hidden">Theme: {theme}</span>
    </button>
  </div>

  <div class="group session">
    <button type="button" class="tool-btn" onclick={ondisconnect} title="Disconnect and leave work running">
      <Icon name="signout" size={16} />
      <span>Disconnect</span>
    </button>

    {#if capabilities.restartWorkstation}
      <button type="button" class="tool-btn" onclick={onrestart} title="Restart workstation only (never reboots PC)">
        <Icon name="refresh" size={16} />
        <span>Restart workstation</span>
      </button>
    {/if}

    {#if capabilities.endWorkstation}
      <button type="button" class="tool-btn danger" onclick={onend} title="Sign out and close all workstation apps">
        <Icon name="power" size={16} />
        <span>End workstation</span>
      </button>
    {/if}
  </div>
</div>

<style>
  /* Opaque neutral surface with fine divider; strictly no backdrop-filter blur. */
  .toolbar-shell {
    position: fixed;
    top: 0;
    inset-inline: 0;
    z-index: var(--z-dock);
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: var(--space-2) var(--space-3);
    padding: var(--space-2) var(--space-3);
    background: var(--panel);
    color: var(--ink);
    border-bottom: 1px solid var(--line);
    box-shadow: var(--shadow-raised);
    transition: transform var(--duration-fast) var(--ease-standard);
  }
  .toolbar-shell.hidden {
    transform: translateY(-100%);
    pointer-events: none;
  }
  .group {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--space-1-5);
    min-width: 0;
  }
  .host-name {
    font-family: var(--font-display);
    font-size: var(--text-sm);
    font-weight: var(--weight-bold);
    padding-inline-end: var(--space-1);
  }
  .tool-btn,
  .tool-select {
    display: inline-flex;
    align-items: center;
    gap: var(--space-1-5);
    min-height: var(--control-height);
    padding: var(--space-1-5) var(--space-3);
    border: 1px solid var(--line-strong);
    border-radius: var(--radius-sm);
    background: var(--panel-raised);
    color: var(--ink);
    font-size: var(--text-xs);
    font-weight: var(--weight-medium);
    cursor: pointer;
  }
  .tool-select {
    max-width: 14rem;
  }
  .tool-btn:hover {
    background: var(--sunken);
  }
  .tool-btn.active {
    border-color: var(--accent);
    background: var(--accent-soft);
    color: var(--accent-text);
  }
  .tool-btn.accent-outline {
    border-color: var(--accent-line);
  }
  .tool-btn.primary {
    background: var(--accent);
    border-color: var(--accent);
    color: var(--accent-ink);
  }
  .tool-btn.primary:hover {
    background: var(--accent-strong);
    border-color: var(--accent-strong);
  }
  .tool-btn.danger {
    border-color: var(--danger-line);
    color: var(--danger);
  }
  .tool-btn.danger:hover {
    background: var(--danger-soft);
    border-color: var(--danger);
  }
  kbd {
    padding: 1px var(--space-1-5);
    border: 1px solid var(--line);
    border-radius: var(--radius-xs);
    background: var(--sunken);
    font-size: var(--text-xs);
    color: var(--ink-2);
  }
  @media (forced-colors: active) {
    .toolbar-shell {
      border-bottom: 2px solid CanvasText;
    }
    .tool-btn.active {
      outline: 2px solid Highlight;
    }
  }
</style>
