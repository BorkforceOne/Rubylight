// Workstations setup, isolation readiness checks, resource profile preference and per-device grants.
// Uses the console's authenticated same-origin JSON + CSRF protocol; never auto-replays 409 conflicts.
import { neutral } from './neutral';

export type WorkstationCheckState = 'pass' | 'blocked' | 'unknown' | 'pending';

export interface WorkstationRepairAction {
  id: string;
  label: string;
  summary: string;
  requires_elevation?: boolean;
  requires_restart?: boolean;
}

export interface WorkstationCheck {
  id: string;
  state: WorkstationCheckState;
  title: string;
  detail: string;
  repair?: WorkstationRepairAction;
}

export type WorkstationProfile = 'balanced' | 'protect_local_gaming' | 'workstation_priority' | 'custom';

export interface WorkstationCustomProfile {
  cpu_percent: number | null;
  bandwidth_mbps: number | null;
  max_fps: number | null;
  gpu_limit_percent: number | null;
}

export interface WorkstationLimitRange {
  min: number;
  max: number;
  step: number;
  default?: number;
}

export interface WorkstationProfileCapabilities {
  cpu_percent: WorkstationLimitRange | null;
  bandwidth_mbps: WorkstationLimitRange | null;
  max_fps: WorkstationLimitRange | null;
  gpu_limit_percent: WorkstationLimitRange | null;
  gpu_limit_supported: boolean;
  gpu_limit_reason?: string | null;
}

export type WorkstationIdleMode = 'preserve' | 'auto_detach' | 'idle_timeout';

export interface WorkstationIdlePolicy {
  mode: WorkstationIdleMode;
  timeout_minutes: number | null;
  disconnect_on_lock: boolean;
}

export type WorkstationSessionPhase =
  | 'idle'
  | 'checking'
  | 'starting'
  | 'active'
  | 'detached'
  | 'blocked'
  | 'ending';

export type WorkstationPresentationMode = 'desktop' | 'apps' | 'single_app';

export interface WorkstationSessionMember {
  id: string;
  device_id?: string;
  name: string;
  role: 'controller' | 'viewer';
  path: WorkstationEventPath;
  connected_at_ms?: number;
  presentation?: WorkstationPresentationMode;
  presentation_label?: string | null;
}

export interface WorkstationTelemetryMetric {
  value: number | null;
  unit: string;
  scope: string;
  limit?: number | null;
  detail?: string | null;
}

export interface WorkstationTelemetry {
  sampled_at_ms?: number;
  cpu?: WorkstationTelemetryMetric | null;
  gpu?: WorkstationTelemetryMetric | null;
  vram?: WorkstationTelemetryMetric | null;
  ram?: WorkstationTelemetryMetric | null;
  bandwidth?: WorkstationTelemetryMetric | null;
  throttled?: boolean;
  throttle_reason?: string | null;
}

export interface WorkstationSession {
  generation: number;
  phase: WorkstationSessionPhase;
  started_at_ms?: number;
  presentation: WorkstationPresentationMode;
  presentation_label?: string | null;
  controller: WorkstationSessionMember | null;
  viewers: WorkstationSessionMember[];
  affected_apps: string[];
  block_reason?: string | null;
  telemetry?: WorkstationTelemetry | null;
}

export interface WorkstationProcess {
  pid: number;
  start_time_ms: number;
  name: string;
  title?: string | null;
  cpu_percent?: number | null;
  memory_mib?: number | null;
  protected?: boolean;
}

export interface WorkstationDisplay {
  id: string;
  label: string;
  width: number;
  height: number;
  refresh_hz?: number | null;
  scale_percent?: number | null;
  orientation?: 'landscape' | 'portrait' | 'landscape_flipped' | 'portrait_flipped';
  primary: boolean;
  virtual?: boolean;
}

export type WorkstationPeripheralClass =
  | 'playback'
  | 'microphone'
  | 'webcam'
  | 'printer'
  | 'usb'
  | 'tablet'
  | 'security_key';

export interface WorkstationPeripheral {
  id: string;
  kind: WorkstationPeripheralClass;
  label: string;
  device_id?: string;
  device_name?: string | null;
  active: boolean;
  direction?: 'input' | 'output' | 'bidirectional' | null;
}

export type WorkstationOverviewReadiness =
  | 'ready'
  | 'needs_setup'
  | 'blocked'
  | 'needs_repair'
  | 'unavailable';

export interface WorkstationOverviewSummary {
  enabled: boolean;
  readiness: WorkstationOverviewReadiness;
  phase?: WorkstationSessionPhase;
  controller?: string | null;
  viewers: string[];
  viewer_count: number;
  next_action?: {
    label: string;
    detail?: string;
    href?: string;
  } | null;
  emergency?: 'disconnecting' | 'approval_required' | null;
}

export interface WorkstationGrant {
  view: boolean;
  control: boolean;
  wan: boolean;
  terminal: boolean;
  clipboard_read: boolean;
  clipboard_write: boolean;
  files_read: boolean;
  files_write: boolean;
  playback: boolean;
  microphone: boolean;
  webcam: boolean;
  printer: boolean;
  usb: boolean;
  tablet: boolean;
  security_key: boolean;
  notifications: boolean;
  require_approval: boolean;
}

export type GrantKey = keyof WorkstationGrant;

export interface WorkstationDevice {
  id: string;
  name: string;
  enabled: boolean;
  grant: WorkstationGrant;
}

export type WorkstationEventKind =
  | 'started'
  | 'resumed'
  | 'handoff'
  | 'viewer_joined'
  | 'declined'
  | 'cancelled'
  | 'expired'
  | 'failed'
  | 'access_saved'
  | 'revoked'
  | 'revoked_all'
  | 'emergency_disconnect';

export type WorkstationEventPath = 'lan' | 'wan' | null;

export interface WorkstationEvent {
  at_ms: number;
  kind: WorkstationEventKind | 'unknown';
  path: WorkstationEventPath;
  device: string | null;
}

export interface WorkstationAccess {
  revision: number;
  profile: WorkstationProfile;
  custom_profile?: WorkstationCustomProfile;
  idle_policy?: WorkstationIdlePolicy;
  devices: WorkstationDevice[];
  activity?: WorkstationEvent[];
  emergency?: 'disconnecting' | 'approval_required';
}

export interface WorkstationCapabilities {
  security_key: boolean;
}

export interface WorkstationStatus {
  enabled: boolean;
  background_mode?: 'workstation' | 'coop_helper' | 'invalid';
  checks: WorkstationCheck[];
  access: WorkstationAccess;
  capabilities?: WorkstationCapabilities;
  profile_capabilities?: WorkstationProfileCapabilities;
  session?: WorkstationSession | null;
  processes?: WorkstationProcess[];
  displays?: WorkstationDisplay[];
  peripherals?: WorkstationPeripheral[];
  repair?: WorkstationRepairAction | null;
}

export interface WorkstationActionReply {
  status?: WorkstationStatus;
  access?: WorkstationAccess;
}

export type WorkstationsCall = <T>(
  method: 'GET' | 'POST',
  path: string,
  body?: unknown,
  timeout?: number,
) => Promise<T>;

/** Every boolean field on a WorkstationGrant in canonical order. */
export const GRANT_KEYS: readonly GrantKey[] = [
  'view',
  'control',
  'wan',
  'terminal',
  'clipboard_read',
  'clipboard_write',
  'files_read',
  'files_write',
  'playback',
  'microphone',
  'webcam',
  'printer',
  'usb',
  'tablet',
  'security_key',
  'notifications',
  'require_approval',
] as const;

/** Optional data, peripheral and terminal rights that require `control` (and therefore `view`). */
export const CONTROL_DEPENDENT_KEYS: readonly GrantKey[] = [
  'terminal',
  'clipboard_read',
  'clipboard_write',
  'files_read',
  'files_write',
  'playback',
  'microphone',
  'webcam',
  'printer',
  'usb',
  'tablet',
  'security_key',
  'notifications',
] as const;

/** Rights that require `view` and remain available in view-only mode without `control`. */
export const VIEW_ONLY_OPTION_KEYS: readonly GrantKey[] = ['wan', 'require_approval'] as const;

/** Newly granting any of these requires explicit confirmation before saving. */
export const SENSITIVE_GRANT_KEYS: readonly GrantKey[] = [
  'wan',
  'terminal',
  'clipboard_read',
  'clipboard_write',
  'files_read',
  'files_write',
  'microphone',
  'webcam',
  'usb',
  'security_key',
] as const;

const CONTROL_DEPENDENT_SET = new Set<GrantKey>(CONTROL_DEPENDENT_KEYS);
const SENSITIVE_SET = new Set<GrantKey>(SENSITIVE_GRANT_KEYS);

export const EMPTY_GRANT: Readonly<WorkstationGrant> = Object.freeze({
  view: false,
  control: false,
  wan: false,
  terminal: false,
  clipboard_read: false,
  clipboard_write: false,
  files_read: false,
  files_write: false,
  playback: false,
  microphone: false,
  webcam: false,
  printer: false,
  usb: false,
  tablet: false,
  security_key: false,
  notifications: false,
  require_approval: false,
});

export interface GrantMeta {
  key: GrantKey;
  label: string;
  hint: string;
  group: 'access' | 'data' | 'peripherals' | 'system';
  requires: 'none' | 'view' | 'control';
  sensitive?: 'internet' | 'sensitive';
  confirmReason?: string;
}

export const GRANT_META: Readonly<Record<GrantKey, GrantMeta>> = {
  view: {
    key: 'view',
    label: 'View workstation',
    hint: 'See the workstation desktop or explicitly shared windows.',
    group: 'access',
    requires: 'none',
  },
  control: {
    key: 'control',
    label: 'Control workstation',
    hint: 'Use keyboard, mouse and applications in the workstation. Requires View workstation.',
    group: 'access',
    requires: 'view',
  },
  wan: {
    key: 'wan',
    label: 'Allow over the internet',
    hint: 'Let this device connect outside your local network. Works for view-only or control.',
    group: 'access',
    requires: 'view',
    sensitive: 'internet',
    confirmReason: 'Allows this device to reach the workstation from outside your local network.',
  },
  require_approval: {
    key: 'require_approval',
    label: 'Require approval at this PC',
    hint: 'Ask for confirmation on this PC before this device attaches. Works for view-only or control.',
    group: 'access',
    requires: 'view',
  },
  clipboard_read: {
    key: 'clipboard_read',
    label: 'Read clipboard',
    hint: 'Read text, images and files copied inside the workstation.',
    group: 'data',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Lets this device read clipboard contents from your signed-in Windows account.',
  },
  clipboard_write: {
    key: 'clipboard_write',
    label: 'Write clipboard',
    hint: 'Paste text, images and files from this device into the workstation.',
    group: 'data',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Lets this device send clipboard text and files into the workstation.',
  },
  files_read: {
    key: 'files_read',
    label: 'Read files',
    hint: 'Browse and download files accessible to your signed-in Windows account.',
    group: 'data',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Lets this device browse and download files from your Windows account.',
  },
  files_write: {
    key: 'files_write',
    label: 'Write files',
    hint: 'Upload, modify and delete files accessible to your signed-in Windows account.',
    group: 'data',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Lets this device upload, modify or delete files under your Windows account.',
  },
  notifications: {
    key: 'notifications',
    label: 'Forward notifications',
    hint: 'Show workstation application notifications on this device.',
    group: 'data',
    requires: 'control',
  },
  playback: {
    key: 'playback',
    label: 'Audio playback',
    hint: 'Receive the workstation audio mix on this device.',
    group: 'peripherals',
    requires: 'control',
  },
  microphone: {
    key: 'microphone',
    label: 'Microphone',
    hint: 'Forward this device’s microphone into the workstation.',
    group: 'peripherals',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Forwards live microphone audio from this device into the workstation.',
  },
  webcam: {
    key: 'webcam',
    label: 'Webcam',
    hint: 'Forward this device’s camera into the workstation.',
    group: 'peripherals',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Forwards camera video from this device into the workstation.',
  },
  printer: {
    key: 'printer',
    label: 'Printer',
    hint: 'Forward workstation print jobs to this device’s printers.',
    group: 'peripherals',
    requires: 'control',
  },
  usb: {
    key: 'usb',
    label: 'Approved USB devices',
    hint: 'Attach explicitly approved USB devices from this device to the workstation.',
    group: 'peripherals',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Allows forwarding approved USB hardware from this device into the workstation.',
  },
  tablet: {
    key: 'tablet',
    label: 'Drawing tablet and pen',
    hint: 'Forward pen pressure, tilt and drawing tablet input.',
    group: 'peripherals',
    requires: 'control',
  },
  security_key: {
    key: 'security_key',
    label: 'Security keys (WebAuthn)',
    hint: 'Use a remote security key or passkey inside the workstation. Controller-only and separate from USB forwarding.',
    group: 'peripherals',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Allows this device to answer security key and passkey requests from workstation apps.',
  },
  terminal: {
    key: 'terminal',
    label: 'Integrated terminal',
    hint: 'Open a workstation shell under your signed-in Windows account.',
    group: 'system',
    requires: 'control',
    sensitive: 'sensitive',
    confirmReason: 'Grants shell command access under your signed-in Windows account.',
  },
};

export interface GrantGroup {
  id: 'access' | 'data' | 'peripherals' | 'system';
  title: string;
  description: string;
  keys: readonly GrantKey[];
}

export const GRANT_GROUPS: readonly GrantGroup[] = [
  {
    id: 'access',
    title: 'Session access',
    description: 'View-only devices can also use internet access and local approval without taking control.',
    keys: ['view', 'control', 'wan', 'require_approval'],
  },
  {
    id: 'data',
    title: 'Data and notifications',
    description: 'Available only when Control workstation is granted.',
    keys: ['clipboard_read', 'clipboard_write', 'files_read', 'files_write', 'notifications'],
  },
  {
    id: 'peripherals',
    title: 'Audio and peripherals',
    description: 'Each peripheral class is granted separately and requires Control workstation.',
    keys: ['playback', 'microphone', 'webcam', 'printer', 'usb', 'tablet', 'security_key'],
  },
  {
    id: 'system',
    title: 'Shell access',
    description: 'Separate from desktop control; runs as the signed-in user, never as the host service.',
    keys: ['terminal'],
  },
] as const;

export interface ProfileOption {
  id: WorkstationProfile;
  label: string;
  hint: string;
  recommended?: boolean;
}

export const PROFILE_OPTIONS: readonly ProfileOption[] = [
  {
    id: 'balanced',
    label: 'Balanced',
    hint: 'Balances workstation responsiveness with local gaming and scales back workstation capture under contention.',
    recommended: true,
  },
  {
    id: 'protect_local_gaming',
    label: 'Protect local gaming',
    hint: 'Prioritizes frame pacing and GPU headroom for games running locally at this PC.',
  },
  {
    id: 'workstation_priority',
    label: 'Workstation priority',
    hint: 'Prioritizes crisp desktop text, input responsiveness and workstation capture consistency.',
  },
  {
    id: 'custom',
    label: 'Custom',
    hint: 'Set explicit workstation CPU, bandwidth, frame rate and supported GPU limits without affecting local games.',
  },
] as const;

export const DEFAULT_CUSTOM_PROFILE: Readonly<WorkstationCustomProfile> = Object.freeze({
  cpu_percent: null,
  bandwidth_mbps: null,
  max_fps: null,
  gpu_limit_percent: null,
});

export const DEFAULT_PROFILE_CAPABILITIES: Readonly<WorkstationProfileCapabilities> = Object.freeze({
  cpu_percent: Object.freeze({ min: 15, max: 100, step: 5, default: 60 }),
  bandwidth_mbps: Object.freeze({ min: 5, max: 150, step: 5, default: 30 }),
  max_fps: Object.freeze({ min: 15, max: 120, step: 5, default: 60 }),
  gpu_limit_percent: null,
  gpu_limit_supported: false,
  gpu_limit_reason: 'This host does not report a workstation-scoped GPU limit control. Global game limiters are never applied.',
});

export const DEFAULT_IDLE_POLICY: Readonly<WorkstationIdlePolicy> = Object.freeze({
  mode: 'preserve',
  timeout_minutes: null,
  disconnect_on_lock: false,
});

export const IDLE_MODE_OPTIONS: readonly {
  id: WorkstationIdleMode;
  label: string;
  hint: string;
  recommended?: boolean;
}[] = [
  {
    id: 'preserve',
    label: 'Preserve indefinitely',
    hint: 'Keep applications, window layout and background jobs running after the last device disconnects.',
    recommended: true,
  },
  {
    id: 'auto_detach',
    label: 'Auto-detach idle attachments',
    hint: 'Disconnect idle remote viewers and controllers after a timeout while keeping workstation apps running.',
  },
  {
    id: 'idle_timeout',
    label: 'End workstation after idle timeout',
    hint: 'Sign out the detached workstation session after the chosen idle window to reclaim host resources.',
  },
] as const;

export const PERIPHERAL_CLASS_LABELS: Readonly<Record<WorkstationPeripheralClass, string>> = {
  playback: 'Audio playback',
  microphone: 'Microphone',
  webcam: 'Webcam',
  printer: 'Printer',
  usb: 'USB device',
  tablet: 'Drawing tablet',
  security_key: 'Security key',
};

const VALID_PROFILES = new Set<string>(PROFILE_OPTIONS.map((option) => option.id));
const VALID_CHECK_STATES = new Set<string>(['pass', 'blocked', 'unknown', 'pending']);
const VALID_IDLE_MODES = new Set<string>(['preserve', 'auto_detach', 'idle_timeout']);
const VALID_SESSION_PHASES = new Set<string>(['idle', 'checking', 'starting', 'active', 'detached', 'blocked', 'ending']);
const VALID_PRESENTATIONS = new Set<string>(['desktop', 'apps', 'single_app']);
const VALID_PERIPHERAL_CLASSES = new Set<string>(Object.keys(PERIPHERAL_CLASS_LABELS));
const VALID_ORIENTATIONS = new Set<string>(['landscape', 'portrait', 'landscape_flipped', 'portrait_flipped']);
const VALID_OVERVIEW_READINESS = new Set<string>(['ready', 'needs_setup', 'blocked', 'needs_repair', 'unavailable']);

export const MAX_ACTIVITY_EVENTS = 32;
export const ACTIVITY_PREVIEW_LIMIT = 6;

type ActivityBadgeTone = 'neutral' | 'ok' | 'warn' | 'danger' | 'accent';

interface ActivityEventMeta {
  label: string;
  detail: string;
  tone: ActivityBadgeTone;
}

const UNKNOWN_EVENT_META: ActivityEventMeta = {
  label: 'Other activity',
  detail: 'Recorded workstation event.',
  tone: 'neutral',
};

const ACTIVITY_EVENT_META: Readonly<Record<WorkstationEventKind, ActivityEventMeta>> = {
  started: {
    label: 'Started',
    detail: 'Started a new workstation session.',
    tone: 'ok',
  },
  resumed: {
    label: 'Resumed',
    detail: 'Reconnected to the running workstation session.',
    tone: 'ok',
  },
  handoff: {
    label: 'Controller handoff',
    detail: 'Took control of the running workstation session.',
    tone: 'accent',
  },
  viewer_joined: {
    label: 'Viewer joined',
    detail: 'Joined the workstation session in view-only mode.',
    tone: 'accent',
  },
  declined: {
    label: 'Declined',
    detail: 'This PC declined the request or could not confirm approval.',
    tone: 'warn',
  },
  cancelled: {
    label: 'Cancelled',
    detail: 'The request was cancelled or interrupted.',
    tone: 'neutral',
  },
  expired: {
    label: 'Expired',
    detail: 'The request timed out before the connection was ready.',
    tone: 'warn',
  },
  failed: {
    label: 'Failed',
    detail: 'The device could not connect to the workstation.',
    tone: 'danger',
  },
  access_saved: {
    label: 'Access saved',
    detail: 'Saved workstation permissions for this device.',
    tone: 'neutral',
  },
  revoked: {
    label: 'Access revoked',
    detail: 'Removed saved workstation permissions for this device.',
    tone: 'warn',
  },
  emergency_disconnect: {
    label: 'Work disconnected at PC',
    detail: 'Everyone was disconnected. Saved permissions stayed the same.',
    tone: 'warn',
  },
  revoked_all: {
    label: 'All access revoked',
    detail: 'Removed saved workstation permissions for all devices.',
    tone: 'danger',
  },
};

const VALID_EVENT_KINDS = new Set(Object.keys(ACTIVITY_EVENT_META));

/** Return a complete WorkstationGrant with all 17 booleans and dependency invariants enforced. */
export function normalizeGrant(raw?: Partial<Record<GrantKey, unknown>> | null): WorkstationGrant {
  const view = raw?.view === true;
  if (!view) return { ...EMPTY_GRANT };

  const control = raw?.control === true;
  const wan = raw?.wan === true;
  const require_approval = raw?.require_approval === true;

  if (!control) {
    return {
      ...EMPTY_GRANT,
      view: true,
      wan,
      require_approval,
    };
  }

  return {
    view: true,
    control: true,
    wan,
    require_approval,
    terminal: raw?.terminal === true,
    clipboard_read: raw?.clipboard_read === true,
    clipboard_write: raw?.clipboard_write === true,
    files_read: raw?.files_read === true,
    files_write: raw?.files_write === true,
    playback: raw?.playback === true,
    microphone: raw?.microphone === true,
    webcam: raw?.webcam === true,
    printer: raw?.printer === true,
    usb: raw?.usb === true,
    tablet: raw?.tablet === true,
    security_key: raw?.security_key === true,
    notifications: raw?.notifications === true,
  };
}

/**
 * Toggle one grant field while enforcing prerequisites and clearing dependent grants on revocation.
 * Never silently enables a prerequisite (e.g. turning `control` on without `view` is a no-op).
 */
export function setGrantField(
  current: WorkstationGrant,
  key: GrantKey,
  nextValue: boolean,
): WorkstationGrant {
  const base = normalizeGrant(current);
  if (nextValue) {
    if (key === 'control' && !base.view) return base;
    if ((key === 'wan' || key === 'require_approval') && !base.view) return base;
    if (CONTROL_DEPENDENT_SET.has(key) && !base.control) return base;
    return normalizeGrant({ ...base, [key]: true });
  }
  return normalizeGrant({ ...base, [key]: false });
}

/**
 * Whether a user may toggle `key` on `device`'s draft form.
 * Disabled devices can never acquire rights they do not already hold on the host;
 * they may only revoke existing rights.
 */
export function canToggleGrantField(
  deviceEnabled: boolean,
  saved: WorkstationGrant,
  draft: WorkstationGrant,
  key: GrantKey,
): boolean {
  const normalizedDraft = normalizeGrant(draft);
  const normalizedSaved = normalizeGrant(saved);
  const currentlyOn = normalizedDraft[key];
  if (!deviceEnabled && key === 'require_approval' && normalizedSaved.require_approval && currentlyOn) return false;

  // Revoking a currently enabled field is always allowed.
  if (currentlyOn) return true;

  // Turning a field ON: disabled devices cannot acquire rights not already saved.
  if (!deviceEnabled && !normalizedSaved[key]) return false;

  // Enforce prerequisites for turning a field ON.
  if (key === 'view') return true;
  if (key === 'control' || key === 'wan' || key === 'require_approval') return normalizedDraft.view;
  if (CONTROL_DEPENDENT_SET.has(key)) return normalizedDraft.control;
  return false;
}

/** Whether `next` satisfies device-enabled rules (disabled devices cannot acquire new rights). */
export function grantAllowedForDevice(
  deviceEnabled: boolean,
  saved: WorkstationGrant,
  next: WorkstationGrant,
): boolean {
  const normalizedSaved = normalizeGrant(saved);
  const normalizedNext = normalizeGrant(next);
  if (deviceEnabled) return true;
  if (normalizedNext.view && normalizedSaved.require_approval && !normalizedNext.require_approval) return false;
  return GRANT_KEYS.every((key) => !normalizedNext[key] || normalizedSaved[key]);
}

export function grantsEqual(a: WorkstationGrant, b: WorkstationGrant): boolean {
  const left = normalizeGrant(a);
  const right = normalizeGrant(b);
  return GRANT_KEYS.every((key) => left[key] === right[key]);
}

export function hasAnyGrant(grant: WorkstationGrant): boolean {
  return normalizeGrant(grant).view;
}

export interface GrantDiff {
  approval: 'required' | 'unattended' | null;
  added: GrantKey[];
  removed: GrantKey[];
  sensitiveAdded: GrantKey[];
  internetAdded: boolean;
}

/** Compute exact added and removed rights between saved and draft grants. */
export function diffGrants(saved: WorkstationGrant, draft: WorkstationGrant): GrantDiff {
  const left = normalizeGrant(saved);
  const right = normalizeGrant(draft);
  const added: GrantKey[] = [];
  const removed: GrantKey[] = [];
  for (const key of GRANT_KEYS) {
    if (key === 'require_approval') continue;
    if (!left[key] && right[key]) added.push(key);
    else if (left[key] && !right[key]) removed.push(key);
  }
  const sensitiveAdded = added.filter((key) => SENSITIVE_SET.has(key));
  return {
    approval: right.view && (!left.view || left.require_approval !== right.require_approval)
      ? (right.require_approval ? 'required' : 'unattended')
      : null,
    added,
    removed,
    sensitiveAdded,
    internetAdded: added.includes('wan'),
  };
}

/** Whether saving this grant diff requires an explicit confirmation dialog. */
export function requiresGrantConfirmation(diff: GrantDiff): boolean {
  return diff.approval === 'unattended' || diff.sensitiveAdded.length > 0;
}

/** Human-friendly display name for a device, never exposing its raw id. */
export function deviceDisplayName(name: string): string {
  const trimmed = name.trim();
  return trimmed || 'Unnamed device';
}

/** Plain-language summary of a device's saved access level. */
export function grantAccessLevel(grant: WorkstationGrant): 'none' | 'view' | 'control' {
  const normalized = normalizeGrant(grant);
  if (!normalized.view) return 'none';
  return normalized.control ? 'control' : 'view';
}

const listFormat = new Intl.ListFormat('en', { style: 'long', type: 'conjunction' });

/** Concise plain-language summary of additional granted rights beyond base view/control. */
export function extraGrantSummary(grant: WorkstationGrant): string {
  const normalized = normalizeGrant(grant);
  const labels: string[] = [];
  for (const key of GRANT_KEYS) {
    if (GRANT_META[key].group === 'access') continue;
    if (normalized[key]) labels.push(GRANT_META[key].label);
  }
  if (labels.length === 0) return '';
  return listFormat.format(labels);
}

export function checkStateLabel(state: WorkstationCheckState): string {
  switch (state) {
    case 'pass':
      return 'Passed';
    case 'blocked':
      return 'Blocked';
    case 'pending':
      return 'Pending';
    case 'unknown':
    default:
      return 'Unknown';
  }
}

/**
 * Static, non-pulsing StatusPill status for each readiness check state.
 * Never uses `streaming` or `busy` so no streaming/activity animation appears.
 */
export function checkStatePill(state: WorkstationCheckState): 'ready' | 'error' | 'warning' | 'idle' {
  switch (state) {
    case 'pass':
      return 'ready';
    case 'blocked':
      return 'error';
    case 'pending':
      return 'warning';
    case 'unknown':
    default:
      return 'idle';
  }
}

export interface CheckSummary {
  total: number;
  pass: number;
  blocked: number;
  pending: number;
  unknown: number;
}

export function summarizeChecks(checks: readonly WorkstationCheck[]): CheckSummary {
  const summary: CheckSummary = { total: checks.length, pass: 0, blocked: 0, pending: 0, unknown: 0 };
  for (const check of checks) {
    if (check.state === 'pass') summary.pass += 1;
    else if (check.state === 'blocked') summary.blocked += 1;
    else if (check.state === 'pending') summary.pending += 1;
    else summary.unknown += 1;
  }
  return summary;
}

export function profileLabel(profile: WorkstationProfile): string {
  return PROFILE_OPTIONS.find((option) => option.id === profile)?.label ?? 'Balanced';
}

export function activityEventMeta(kind: string): ActivityEventMeta {
  if (VALID_EVENT_KINDS.has(kind)) {
    return ACTIVITY_EVENT_META[kind as WorkstationEventKind];
  }
  return UNKNOWN_EVENT_META;
}

export function activityPathMeta(
  path: WorkstationEventPath,
): { label: string; tone: 'neutral' | 'warn' } | null {
  if (path === 'lan') return { label: 'Local network', tone: 'neutral' };
  if (path === 'wan') return { label: 'Internet', tone: 'warn' };
  return null;
}

export function activityDeviceLabel(
  kind: string,
  device: string | null | undefined,
): string | null {
  if (kind === 'revoked_all' || kind === 'emergency_disconnect') return null;
  if (typeof device !== 'string') return 'Former device';
  const cleaned = neutral(device.trim()).trim();
  return cleaned || 'Former device';
}

const activityTimeFormat = new Intl.DateTimeFormat(undefined, {
  dateStyle: 'medium',
  timeStyle: 'short',
});

export function formatActivityTime(atMs: number): { label: string; iso: string | null } {
  if (typeof atMs !== 'number' || !Number.isFinite(atMs) || atMs <= 0) {
    return { label: 'Time unavailable', iso: null };
  }
  const date = new Date(atMs);
  if (Number.isNaN(date.getTime())) {
    return { label: 'Time unavailable', iso: null };
  }
  try {
    return {
      label: activityTimeFormat.format(date),
      iso: date.toISOString(),
    };
  } catch {
    return {
      label: date.toLocaleString(),
      iso: date.toISOString(),
    };
  }
}

export function normalizeActivityEvent(raw: unknown): WorkstationEvent | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  if (typeof entry.kind !== 'string' || !entry.kind.trim()) return null;
  const kind: WorkstationEventKind | 'unknown' = VALID_EVENT_KINDS.has(entry.kind)
    ? (entry.kind as WorkstationEventKind)
    : 'unknown';
  const at_ms =
    typeof entry.at_ms === 'number' && Number.isFinite(entry.at_ms) && entry.at_ms >= 0
      ? Math.trunc(entry.at_ms)
      : 0;
  if (kind === 'emergency_disconnect') return { at_ms, kind, device: null, path: null };
  const path: WorkstationEventPath = entry.path === 'lan' || entry.path === 'wan' ? entry.path : null;
  let device: string | null = null;
  if (kind !== 'revoked_all' && typeof entry.device === 'string') {
    const cleaned = neutral(entry.device.trim()).trim();
    device = cleaned || null;
  }
  return { at_ms, kind, path, device };
}

export function normalizeActivity(raw: unknown): WorkstationEvent[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const events: WorkstationEvent[] = [];
  const limit = Math.min(raw.length, MAX_ACTIVITY_EVENTS);
  for (let i = 0; i < limit; i += 1) {
    const normalized = normalizeActivityEvent(raw[i]);
    if (normalized) events.push(normalized);
  }
  return events;
}

function cleanBoundedInt(value: unknown, min: number, max: number): number | null {
  if (typeof value !== 'number' || !Number.isFinite(value)) return null;
  const rounded = Math.round(value);
  if (rounded < min || rounded > max) return null;
  return rounded;
}

function cleanPositiveNumber(value: unknown): number | null {
  if (typeof value !== 'number' || !Number.isFinite(value) || value < 0) return null;
  return value;
}

function normalizeLimitRange(raw: unknown): WorkstationLimitRange | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  if (typeof entry.min !== 'number' || typeof entry.max !== 'number') return null;
  if (!Number.isFinite(entry.min) || !Number.isFinite(entry.max) || entry.max < entry.min) return null;
  const step = typeof entry.step === 'number' && Number.isFinite(entry.step) && entry.step > 0 ? entry.step : 1;
  const range: WorkstationLimitRange = { min: entry.min, max: entry.max, step };
  if (typeof entry.default === 'number' && Number.isFinite(entry.default)) {
    range.default = Math.min(entry.max, Math.max(entry.min, entry.default));
  }
  return range;
}

export function normalizeCustomProfile(raw: unknown): WorkstationCustomProfile {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { ...DEFAULT_CUSTOM_PROFILE };
  }
  const entry = raw as Record<string, unknown>;
  return {
    cpu_percent: cleanBoundedInt(entry.cpu_percent, 1, 100),
    bandwidth_mbps: cleanBoundedInt(entry.bandwidth_mbps, 1, 1000),
    max_fps: cleanBoundedInt(entry.max_fps, 5, 240),
    gpu_limit_percent: cleanBoundedInt(entry.gpu_limit_percent, 1, 100),
  };
}

export function customProfilesEqual(a?: WorkstationCustomProfile | null, b?: WorkstationCustomProfile | null): boolean {
  const left = normalizeCustomProfile(a);
  const right = normalizeCustomProfile(b);
  return (
    left.cpu_percent === right.cpu_percent &&
    left.bandwidth_mbps === right.bandwidth_mbps &&
    left.max_fps === right.max_fps &&
    left.gpu_limit_percent === right.gpu_limit_percent
  );
}

export function normalizeProfileCapabilities(raw: unknown): WorkstationProfileCapabilities | undefined {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return undefined;
  const entry = raw as Record<string, unknown>;
  const gpuRange = normalizeLimitRange(entry.gpu_limit_percent);
  const gpuSupported = entry.gpu_limit_supported === true && gpuRange !== null;
  return {
    cpu_percent: normalizeLimitRange(entry.cpu_percent),
    bandwidth_mbps: normalizeLimitRange(entry.bandwidth_mbps),
    max_fps: normalizeLimitRange(entry.max_fps),
    gpu_limit_percent: gpuSupported ? gpuRange : null,
    gpu_limit_supported: gpuSupported,
    gpu_limit_reason:
      typeof entry.gpu_limit_reason === 'string' && entry.gpu_limit_reason.trim()
        ? neutral(entry.gpu_limit_reason.trim())
        : null,
  };
}

export function normalizeIdlePolicy(raw: unknown): WorkstationIdlePolicy | undefined {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return undefined;
  const entry = raw as Record<string, unknown>;
  const mode: WorkstationIdleMode =
    typeof entry.mode === 'string' && VALID_IDLE_MODES.has(entry.mode)
      ? (entry.mode as WorkstationIdleMode)
      : 'preserve';
  const timeout_minutes =
    mode === 'preserve' ? null : cleanBoundedInt(entry.timeout_minutes, 1, 1440) ?? 30;
  return {
    mode,
    timeout_minutes,
    disconnect_on_lock: entry.disconnect_on_lock === true,
  };
}

export function idlePoliciesEqual(a?: WorkstationIdlePolicy | null, b?: WorkstationIdlePolicy | null): boolean {
  const left = normalizeIdlePolicy(a) ?? DEFAULT_IDLE_POLICY;
  const right = normalizeIdlePolicy(b) ?? DEFAULT_IDLE_POLICY;
  return (
    left.mode === right.mode &&
    left.timeout_minutes === right.timeout_minutes &&
    left.disconnect_on_lock === right.disconnect_on_lock
  );
}

export function idlePolicySummary(policy?: WorkstationIdlePolicy | null): string {
  const normalized = normalizeIdlePolicy(policy) ?? DEFAULT_IDLE_POLICY;
  const base =
    normalized.mode === 'preserve'
      ? 'Preserve indefinitely'
      : normalized.mode === 'auto_detach'
        ? `Auto-detach after ${normalized.timeout_minutes ?? 30} min`
        : `End after ${normalized.timeout_minutes ?? 30} min idle`;
  return normalized.disconnect_on_lock ? `${base} · Disconnect on lock` : base;
}

function normalizeRepairAction(raw: unknown): WorkstationRepairAction | undefined {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return undefined;
  const entry = raw as Record<string, unknown>;
  if (typeof entry.id !== 'string' || !entry.id.trim() || typeof entry.label !== 'string' || !entry.label.trim()) {
    return undefined;
  }
  return {
    id: entry.id.trim(),
    label: neutral(entry.label.trim()),
    summary: neutral(typeof entry.summary === 'string' ? entry.summary.trim() : ''),
    requires_elevation: entry.requires_elevation === true,
    requires_restart: entry.requires_restart === true,
  };
}

function normalizeSessionMember(raw: unknown, fallbackRole: 'controller' | 'viewer'): WorkstationSessionMember | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  const id = typeof entry.id === 'string' && entry.id.trim() ? entry.id.trim() : '';
  if (!id) return null;
  const role: 'controller' | 'viewer' =
    entry.role === 'controller' || entry.role === 'viewer' ? entry.role : fallbackRole;
  const path: WorkstationEventPath = entry.path === 'lan' || entry.path === 'wan' ? entry.path : null;
  const name = typeof entry.name === 'string' && entry.name.trim() ? neutral(entry.name.trim()) : 'Unnamed device';
  const member: WorkstationSessionMember = { id, name, role, path };
  if (typeof entry.device_id === 'string' && entry.device_id.trim()) member.device_id = entry.device_id.trim();
  if (typeof entry.connected_at_ms === 'number' && Number.isFinite(entry.connected_at_ms) && entry.connected_at_ms > 0) {
    member.connected_at_ms = Math.trunc(entry.connected_at_ms);
  }
  if (typeof entry.presentation === 'string' && VALID_PRESENTATIONS.has(entry.presentation)) {
    member.presentation = entry.presentation as WorkstationPresentationMode;
  }
  if (typeof entry.presentation_label === 'string' && entry.presentation_label.trim()) {
    member.presentation_label = neutral(entry.presentation_label.trim());
  }
  return member;
}

function normalizeTelemetryMetric(raw: unknown): WorkstationTelemetryMetric | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  if (typeof entry.unit !== 'string' || typeof entry.scope !== 'string') return null;
  return {
    value: cleanPositiveNumber(entry.value),
    unit: entry.unit.trim(),
    scope: neutral(entry.scope.trim()),
    limit: cleanPositiveNumber(entry.limit),
    detail: typeof entry.detail === 'string' && entry.detail.trim() ? neutral(entry.detail.trim()) : null,
  };
}

function normalizeTelemetry(raw: unknown): WorkstationTelemetry | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  return {
    sampled_at_ms:
      typeof entry.sampled_at_ms === 'number' && Number.isFinite(entry.sampled_at_ms) && entry.sampled_at_ms > 0
        ? Math.trunc(entry.sampled_at_ms)
        : undefined,
    cpu: normalizeTelemetryMetric(entry.cpu),
    gpu: normalizeTelemetryMetric(entry.gpu),
    vram: normalizeTelemetryMetric(entry.vram),
    ram: normalizeTelemetryMetric(entry.ram),
    bandwidth: normalizeTelemetryMetric(entry.bandwidth),
    throttled: entry.throttled === true,
    throttle_reason:
      typeof entry.throttle_reason === 'string' && entry.throttle_reason.trim()
        ? neutral(entry.throttle_reason.trim())
        : null,
  };
}

export function normalizeSession(raw: unknown): WorkstationSession | null | undefined {
  if (raw === undefined) return undefined;
  if (raw === null) return null;
  if (typeof raw !== 'object' || Array.isArray(raw)) return null;
  const entry = raw as Record<string, unknown>;
  const generation =
    typeof entry.generation === 'number' && Number.isSafeInteger(entry.generation) && entry.generation >= 0
      ? entry.generation
      : null;
  const phase =
    typeof entry.phase === 'string' && VALID_SESSION_PHASES.has(entry.phase)
      ? (entry.phase as WorkstationSessionPhase)
      : null;
  if (generation === null || phase === null) return null;
  const presentation: WorkstationPresentationMode =
    typeof entry.presentation === 'string' && VALID_PRESENTATIONS.has(entry.presentation)
      ? (entry.presentation as WorkstationPresentationMode)
      : 'desktop';
  const viewers = Array.isArray(entry.viewers)
    ? entry.viewers
        .map((item) => normalizeSessionMember(item, 'viewer'))
        .filter((item): item is WorkstationSessionMember => item !== null)
    : [];
  const affected_apps = Array.isArray(entry.affected_apps)
    ? entry.affected_apps
        .filter((item): item is string => typeof item === 'string' && item.trim().length > 0)
        .map((item) => neutral(item.trim()))
        .slice(0, 64)
    : [];
  const session: WorkstationSession = {
    generation,
    phase,
    presentation,
    presentation_label:
      typeof entry.presentation_label === 'string' && entry.presentation_label.trim()
        ? neutral(entry.presentation_label.trim())
        : null,
    controller: normalizeSessionMember(entry.controller, 'controller'),
    viewers,
    affected_apps,
    block_reason:
      typeof entry.block_reason === 'string' && entry.block_reason.trim()
        ? neutral(entry.block_reason.trim())
        : null,
    telemetry: normalizeTelemetry(entry.telemetry),
  };
  if (typeof entry.started_at_ms === 'number' && Number.isFinite(entry.started_at_ms) && entry.started_at_ms > 0) {
    session.started_at_ms = Math.trunc(entry.started_at_ms);
  }
  return session;
}

export function normalizeProcesses(raw: unknown): WorkstationProcess[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const list: WorkstationProcess[] = [];
  for (const item of raw.slice(0, 256)) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const entry = item as Record<string, unknown>;
    if (
      typeof entry.pid !== 'number' ||
      !Number.isSafeInteger(entry.pid) ||
      entry.pid <= 0 ||
      typeof entry.start_time_ms !== 'number' ||
      !Number.isSafeInteger(entry.start_time_ms) ||
      entry.start_time_ms <= 0 ||
      typeof entry.name !== 'string' ||
      !entry.name.trim()
    ) {
      continue;
    }
    list.push({
      pid: entry.pid,
      start_time_ms: entry.start_time_ms,
      name: neutral(entry.name.trim()),
      title: typeof entry.title === 'string' && entry.title.trim() ? neutral(entry.title.trim()) : null,
      cpu_percent: cleanPositiveNumber(entry.cpu_percent),
      memory_mib: cleanPositiveNumber(entry.memory_mib),
      protected: entry.protected === true,
    });
  }
  return list;
}

export function normalizeDisplays(raw: unknown): WorkstationDisplay[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const list: WorkstationDisplay[] = [];
  for (const item of raw.slice(0, 16)) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const entry = item as Record<string, unknown>;
    if (
      typeof entry.id !== 'string' ||
      !entry.id.trim() ||
      typeof entry.width !== 'number' ||
      !Number.isFinite(entry.width) ||
      entry.width <= 0 ||
      typeof entry.height !== 'number' ||
      !Number.isFinite(entry.height) ||
      entry.height <= 0
    ) {
      continue;
    }
    list.push({
      id: entry.id.trim(),
      label: typeof entry.label === 'string' && entry.label.trim() ? neutral(entry.label.trim()) : `Display ${list.length + 1}`,
      width: Math.round(entry.width),
      height: Math.round(entry.height),
      refresh_hz: cleanPositiveNumber(entry.refresh_hz),
      scale_percent: cleanPositiveNumber(entry.scale_percent),
      orientation:
        typeof entry.orientation === 'string' && VALID_ORIENTATIONS.has(entry.orientation)
          ? (entry.orientation as WorkstationDisplay['orientation'])
          : undefined,
      primary: entry.primary === true,
      virtual: entry.virtual === true,
    });
  }
  return list;
}

export function normalizePeripherals(raw: unknown): WorkstationPeripheral[] | undefined {
  if (!Array.isArray(raw)) return undefined;
  const list: WorkstationPeripheral[] = [];
  for (const item of raw.slice(0, 64)) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const entry = item as Record<string, unknown>;
    if (
      typeof entry.id !== 'string' ||
      !entry.id.trim() ||
      typeof entry.kind !== 'string' ||
      !VALID_PERIPHERAL_CLASSES.has(entry.kind)
    ) {
      continue;
    }
    const kind = entry.kind as WorkstationPeripheralClass;
    list.push({
      id: entry.id.trim(),
      kind,
      label:
        typeof entry.label === 'string' && entry.label.trim()
          ? neutral(entry.label.trim())
          : PERIPHERAL_CLASS_LABELS[kind],
      device_id: typeof entry.device_id === 'string' && entry.device_id.trim() ? entry.device_id.trim() : undefined,
      device_name:
        typeof entry.device_name === 'string' && entry.device_name.trim()
          ? neutral(entry.device_name.trim())
          : null,
      active: entry.active === true,
      direction:
        entry.direction === 'input' || entry.direction === 'output' || entry.direction === 'bidirectional'
          ? entry.direction
          : null,
    });
  }
  return list;
}

export function sessionPhaseLabel(phase: WorkstationSessionPhase): string {
  switch (phase) {
    case 'active':
      return 'Active';
    case 'detached':
      return 'Detached (running)';
    case 'checking':
      return 'Checking isolation';
    case 'starting':
      return 'Starting';
    case 'blocked':
      return 'Blocked';
    case 'ending':
      return 'Ending';
    case 'idle':
    default:
      return 'Idle';
  }
}

export function sessionPhasePill(phase: WorkstationSessionPhase): 'ready' | 'warning' | 'error' | 'idle' {
  switch (phase) {
    case 'active':
      return 'ready';
    case 'detached':
    case 'checking':
    case 'starting':
    case 'ending':
      return 'warning';
    case 'blocked':
      return 'error';
    case 'idle':
    default:
      return 'idle';
  }
}

export function presentationLabel(mode: WorkstationPresentationMode, customLabel?: string | null): string {
  if (customLabel) return customLabel;
  switch (mode) {
    case 'desktop':
      return 'Full workstation desktop';
    case 'apps':
      return 'Shared app windows';
    case 'single_app':
      return 'Single application';
  }
}

export function extractWorkstationOverview(
  metadata: unknown,
  sessionStatus?: unknown,
): WorkstationOverviewSummary | null {
  const pick = (container: unknown): Record<string, unknown> | null => {
    if (!container || typeof container !== 'object' || Array.isArray(container)) return null;
    const candidate = (container as Record<string, unknown>).workstation;
    if (!candidate || typeof candidate !== 'object' || Array.isArray(candidate)) return null;
    return candidate as Record<string, unknown>;
  };
  const raw = pick(sessionStatus) ?? pick(metadata);
  if (!raw) return null;
  const enabled = raw.enabled === true;
  const readiness: WorkstationOverviewReadiness =
    typeof raw.readiness === 'string' && VALID_OVERVIEW_READINESS.has(raw.readiness)
      ? (raw.readiness as WorkstationOverviewReadiness)
      : enabled
        ? 'ready'
        : 'unavailable';
  const phase =
    typeof raw.phase === 'string' && VALID_SESSION_PHASES.has(raw.phase)
      ? (raw.phase as WorkstationSessionPhase)
      : undefined;
  const controller =
    typeof raw.controller === 'string' && raw.controller.trim() ? neutral(raw.controller.trim()) : null;
  const viewers = Array.isArray(raw.viewers)
    ? raw.viewers
        .filter((item): item is string => typeof item === 'string' && item.trim().length > 0)
        .map((item) => neutral(item.trim()))
        .slice(0, 16)
    : [];
  const viewer_count =
    typeof raw.viewer_count === 'number' && Number.isSafeInteger(raw.viewer_count) && raw.viewer_count >= 0
      ? Math.max(raw.viewer_count, viewers.length)
      : viewers.length;
  let next_action: WorkstationOverviewSummary['next_action'] = null;
  if (raw.next_action && typeof raw.next_action === 'object' && !Array.isArray(raw.next_action)) {
    const action = raw.next_action as Record<string, unknown>;
    if (typeof action.label === 'string' && action.label.trim()) {
      const href =
        typeof action.href === 'string' && action.href.startsWith('/') ? action.href : '/workstations';
      next_action = {
        label: neutral(action.label.trim()),
        detail: typeof action.detail === 'string' && action.detail.trim() ? neutral(action.detail.trim()) : undefined,
        href,
      };
    }
  }
  const emergency =
    raw.emergency === 'disconnecting' || raw.emergency === 'approval_required' ? raw.emergency : null;
  return { enabled, readiness, phase, controller, viewers, viewer_count, next_action, emergency };
}

function normalizeCheck(raw: Partial<WorkstationCheck>, index: number): WorkstationCheck {
  const state = typeof raw.state === 'string' && VALID_CHECK_STATES.has(raw.state)
    ? (raw.state as WorkstationCheckState)
    : 'unknown';
  const repair = normalizeRepairAction(raw.repair);
  return {
    id: typeof raw.id === 'string' && raw.id ? raw.id : `check-${index}`,
    state,
    title: neutral(typeof raw.title === 'string' ? raw.title : 'Host readiness check'),
    detail: neutral(typeof raw.detail === 'string' ? raw.detail : ''),
    ...(repair ? { repair } : {}),
  };
}

export function normalizeAccess(raw: unknown): WorkstationAccess {
  const data = (raw && typeof raw === 'object' ? raw : {}) as Partial<WorkstationAccess>;
  const { revision, profile, devices } = data;
  // A stale or incomplete response cannot be safely used as the basis
  // for editing grants. Never synthesize a revision or omit devices.
  if (typeof revision !== 'number' || !Number.isSafeInteger(revision) || revision < 0 ||
      !profile || !VALID_PROFILES.has(profile) || !Array.isArray(devices) || devices.length > 256) {
    throw new Error('The host returned invalid workstation settings. Refresh to try again.');
  }
  const seen = new Set<string>();
  const normalizedDevices: WorkstationDevice[] = [];
  for (const device of devices) {
    const normalized = normalizeGrant(device?.grant);
    const grantValid = Boolean(device?.grant) && GRANT_KEYS.every((key) => {
      const value = device.grant[key];
      // `security_key` is additive; older hosts omit it (defaulting to false).
      if (key === 'security_key' && value === undefined) return normalized[key] === false;
      return typeof value === 'boolean' && value === normalized[key];
    });
    if (!device || typeof device.id !== 'string' || !/^[a-f0-9]{64}$/.test(device.id) || seen.has(device.id) ||
        typeof device.name !== 'string' || typeof device.enabled !== 'boolean' || !grantValid) {
      throw new Error('The host returned invalid device permissions. Refresh to try again.');
    }
    seen.add(device.id);
    normalizedDevices.push({ ...device, grant: normalized });
  }
  const activity = normalizeActivity(data.activity);
  const access: WorkstationAccess = { revision, profile, devices: normalizedDevices };
  if (data.custom_profile !== undefined) {
    access.custom_profile = normalizeCustomProfile(data.custom_profile);
  }
  const idlePolicy = normalizeIdlePolicy(data.idle_policy);
  if (idlePolicy !== undefined) {
    access.idle_policy = idlePolicy;
  }
  if (activity !== undefined) access.activity = activity;
  if (data.emergency === 'disconnecting' || data.emergency === 'approval_required') {
    access.emergency = data.emergency;
  }
  return access;
}

export function normalizeStatus(raw: unknown): WorkstationStatus {
  const data = (raw && typeof raw === 'object' ? raw : {}) as Partial<WorkstationStatus>;
  const checks = Array.isArray(data.checks)
    ? data.checks.map((item, index) => normalizeCheck((item ?? {}) as Partial<WorkstationCheck>, index))
    : [];
  const profileCapabilities = normalizeProfileCapabilities(data.profile_capabilities);
  const session = normalizeSession(data.session);
  const processes = normalizeProcesses(data.processes);
  const displays = normalizeDisplays(data.displays);
  const peripherals = normalizePeripherals(data.peripherals);
  const repair = normalizeRepairAction(data.repair);
  return {
    enabled: data.enabled === true,
    ...(data.background_mode === 'workstation' || data.background_mode === 'coop_helper' || data.background_mode === 'invalid'
      ? { background_mode: data.background_mode }
      : {}),
    checks,
    access: normalizeAccess(data.access),
    ...(profileCapabilities !== undefined ? { profile_capabilities: profileCapabilities } : {}),
    ...(session !== undefined ? { session } : {}),
    ...(processes !== undefined ? { processes } : {}),
    ...(displays !== undefined ? { displays } : {}),
    ...(peripherals !== undefined ? { peripherals } : {}),
    ...(repair !== undefined ? { repair } : {}),
  };
}

function normalizeActionReply(raw: unknown): WorkstationActionReply {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return {};
  const record = raw as Record<string, unknown>;
  if ('access' in record) {
    return { status: normalizeStatus(raw) };
  }
  if ('revision' in record && 'profile' in record && 'devices' in record) {
    return { access: normalizeAccess(raw) };
  }
  return {};
}

/** Endpoint bindings matching `dvrEndpoints(call)` so the same contract works with any authenticated JSON transport. */
export function workstationsEndpoints(call: WorkstationsCall) {
  return {
    status: async (): Promise<WorkstationStatus> => normalizeStatus(await call<unknown>('GET', '/api/workstations')),
    saveGrant: async (
      expectedRevision: number,
      id: string,
      grant: WorkstationGrant,
    ): Promise<WorkstationAccess> =>
      normalizeAccess(
        await call<unknown>('POST', '/api/workstations', {
          op: 'grant',
          expected_revision: expectedRevision,
          id,
          grant: normalizeGrant(grant),
        }),
      ),
    saveProfile: async (
      expectedRevision: number,
      profile: WorkstationProfile,
      customProfile?: WorkstationCustomProfile,
    ): Promise<WorkstationAccess> =>
      normalizeAccess(
        await call<unknown>('POST', '/api/workstations', {
          op: 'profile',
          expected_revision: expectedRevision,
          profile,
          ...(profile === 'custom' && customProfile
            ? { custom_profile: normalizeCustomProfile(customProfile) }
            : {}),
        }),
      ),
    saveIdlePolicy: async (
      expectedRevision: number,
      idlePolicy: WorkstationIdlePolicy,
    ): Promise<WorkstationAccess> =>
      normalizeAccess(
        await call<unknown>('POST', '/api/workstations', {
          op: 'idle_policy',
          expected_revision: expectedRevision,
          idle_policy: normalizeIdlePolicy(idlePolicy) ?? DEFAULT_IDLE_POLICY,
        }),
      ),
    revokeAll: async (expectedRevision: number): Promise<WorkstationAccess> =>
      normalizeAccess(
        await call<unknown>('POST', '/api/workstations', {
          op: 'revoke_all',
          expected_revision: expectedRevision,
        }),
      ),
    disconnectController: async (
      expectedRevision: number,
      generation: number,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'disconnect_controller',
          expected_revision: expectedRevision,
          generation,
        }),
      ),
    removeViewer: async (
      expectedRevision: number,
      generation: number,
      visitId: string,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'remove_viewer',
          expected_revision: expectedRevision,
          generation,
          visit_id: visitId,
        }),
      ),
    revokeViewer: async (
      expectedRevision: number,
      generation: number,
      visitId: string,
      deviceId?: string,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'revoke_viewer',
          expected_revision: expectedRevision,
          generation,
          visit_id: visitId,
          ...(deviceId ? { device_id: deviceId } : {}),
        }),
      ),
    emergencyDisconnect: async (expectedRevision: number): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'emergency_disconnect',
          expected_revision: expectedRevision,
        }),
      ),
    restartSession: async (
      expectedRevision: number,
      generation: number,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'restart_session',
          expected_revision: expectedRevision,
          generation,
        }),
      ),
    endSession: async (
      expectedRevision: number,
      generation: number,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'end_session',
          expected_revision: expectedRevision,
          generation,
        }),
      ),
    terminateProcess: async (
      expectedRevision: number,
      generation: number,
      pid: number,
      startTimeMs: number,
    ): Promise<WorkstationActionReply> => {
      if (!Number.isSafeInteger(pid) || pid <= 0 || !Number.isSafeInteger(startTimeMs) || startTimeMs <= 0) {
        throw new Error('Process termination requires both a verified process ID and start time.');
      }
      return normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'terminate_process',
          expected_revision: expectedRevision,
          generation,
          pid,
          start_time_ms: startTimeMs,
        }),
      );
    },
    detachPeripheral: async (
      expectedRevision: number,
      generation: number,
      kind: WorkstationPeripheralClass,
      attachmentId?: string,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'detach_peripheral',
          expected_revision: expectedRevision,
          generation,
          kind,
          ...(attachmentId ? { attachment_id: attachmentId } : {}),
        }),
      ),
    revokePeripheral: async (
      expectedRevision: number,
      generation: number,
      kind: WorkstationPeripheralClass,
      deviceId?: string,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'revoke_peripheral',
          expected_revision: expectedRevision,
          generation,
          kind,
          ...(deviceId ? { device_id: deviceId } : {}),
        }),
      ),
    runRepair: async (
      expectedRevision: number,
      repairId: string,
    ): Promise<WorkstationActionReply> =>
      normalizeActionReply(
        await call<unknown>('POST', '/api/workstations', {
          op: 'repair',
          expected_revision: expectedRevision,
          repair_id: repairId,
        }),
      ),
  };
}
