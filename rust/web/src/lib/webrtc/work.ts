// Standalone Browser Workstation client (docs/designs/32-workstation-mode.md, §§3–4).
//
// Strictly isolated from the admin console, /play/ and /guest/:
// * Authorizes only via POST /work/auth with `credentials: 'omit'` (never reads or sends
//   admin-console cookies, CSRF tokens, or /guest invite hashes).
// * Holds an expiring grant token in memory only and refuses stale or expired grants.
// * Signals over `/work/signal` using the dedicated `rubylight.work.v1` subprotocol.
// * Exposes clipboard, file transfer, playback and microphone controls only when BOTH
//   browser-supported AND explicitly host-granted (and never for view-only sessions).

import { neutral } from '../neutral';
import { Held, INPUT_LABEL, INPUT_OPTIONS, MoveQueue, type InputMessage } from './input';
import { Signalling, SignallingError, type Message } from './signalling';
import type { SurfaceInputStream } from './surface-input';

export const WORK_PROTOCOL = 'rubylight.work.v1';
export const WORK_AUTH_ENDPOINT = '/work/auth';
export const WORK_CONTROL_LABEL = 'work-control';
export const WORK_FILE_CHUNK_BYTES = 16 * 1024;
export const WORK_FILE_MAX_BYTES = 64 * 1024 * 1024;
const WORK_FILE_HIGH_WATER_BYTES = 256 * 1024;
export const INPUT_RELEASE_SHORTCUT_LABEL = 'Ctrl+Alt+Shift+R';

export type WorkRole = 'controller' | 'viewer';
export type WorkPhase = 'auth' | 'approving' | 'connecting' | 'streaming' | 'disconnected' | 'ended';
export type WorkNetworkPath = 'lan' | 'wan' | 'unknown';
export type WorkTheme = 'system' | 'light' | 'dark';

export interface WorkBrowserPermissions {
  control: boolean;
  clipboardRead: boolean;
  clipboardWrite: boolean;
  filesRead: boolean;
  filesWrite: boolean;
  playback: boolean;
  microphone: boolean;
  handoff: boolean;
  manageAudience: boolean;
  restartWorkstation: boolean;
  endWorkstation: boolean;
}

export interface WorkBrowserCapabilities {
  secureContext: boolean;
  clipboardRead: boolean;
  clipboardWrite: boolean;
  filePicker: boolean;
  audioOutput: boolean;
  microphone: boolean;
  fullscreen: boolean;
  pointerLock: boolean;
}

export interface EffectiveWorkCapabilities {
  control: boolean;
  clipboardRead: boolean;
  clipboardWrite: boolean;
  filesRead: boolean;
  filesWrite: boolean;
  playback: boolean;
  microphone: boolean;
  handoff: boolean;
  manageAudience: boolean;
  restartWorkstation: boolean;
  endWorkstation: boolean;
}

export interface WorkDisplayTarget {
  id: string;
  label: string;
  width: number;
  height: number;
  primary: boolean;
}

export interface WorkPresentationTarget {
  id: string;
  kind: 'desktop' | 'apps' | 'single_app';
  label: string;
}

export interface WorkAudienceMember {
  id: string;
  name: string;
  role: WorkRole;
  path: WorkNetworkPath;
  presentationLabel?: string | null;
}

export interface WorkIndicators {
  microphoneActive: boolean;
  recordingActive: boolean;
  sharingDesktop: boolean;
  viewerCount: number;
  inputCaptured: boolean;
}

export interface WorkAuthGrant {
  grantToken: string;
  expiresAtMs: number;
  hostName: string;
  generation: number;
  role: WorkRole;
  deviceName: string;
  path: WorkNetworkPath;
  permissions: WorkBrowserPermissions;
  displays: WorkDisplayTarget[];
  presentations: WorkPresentationTarget[];
  activeDisplayId: string | null;
  activePresentationId: string | null;
  audience: WorkAudienceMember[];
  affectedApps: string[];
  approvalRequired: boolean;
  approvalPending: boolean;
  approvalExpiresAtMs: number | null;
}

export interface WorkAuthRequest {
  code: string;
  deviceName: string;
  requestedRole: WorkRole;
}

export interface WorkDiagnosticItem {
  id: string;
  label: string;
  state: 'ok' | 'warn' | 'blocked' | 'info';
  detail: string;
  recovery?: string;
}

export interface WorkEnding {
  code: string;
  message: string;
  recoverable: boolean;
  recoveryStep: string;
  /** True when the workstation session itself remains running on the PC (normal disconnect). */
  workstationPreserved: boolean;
}

export interface WorkFileOfferEntry {
  name: string;
  size: number;
  mime?: string;
}

export interface WorkFileOffer {
  transferId: string;
  files: WorkFileOfferEntry[];
  totalBytes: number;
}

export type WorkFileTransferState =
  | 'offered'
  | 'accepted'
  | 'in_progress'
  | 'completed'
  | 'rejected'
  | 'failed'
  | 'cancelled';

export interface WorkFileTransferUpdate {
  transferId: string;
  state: WorkFileTransferState;
  name?: string;
  bytesTransferred?: number;
  totalBytes?: number;
  message?: string;
}

export interface WorkFileSendResult {
  transferId: string;
  name: string;
  totalBytes: number;
  totalChunks: number;
}

export interface WorkFileSendInput {
  name: string;
  size: number;
  type?: string;
  arrayBuffer(): Promise<ArrayBuffer>;
}

export const EMPTY_WORK_PERMISSIONS: Readonly<WorkBrowserPermissions> = Object.freeze({
  control: false,
  clipboardRead: false,
  clipboardWrite: false,
  filesRead: false,
  filesWrite: false,
  playback: false,
  microphone: false,
  handoff: false,
  manageAudience: false,
  restartWorkstation: false,
  endWorkstation: false,
});

export function workSignalUrl(page: { protocol: string; host: string }): string {
  return `${page.protocol === 'https:' ? 'wss' : 'ws'}://${page.host}/work/signal`;
}

/**
 * Always-usable local input release shortcut: Ctrl+Alt+Shift+R (primary workstation release)
 * or Ctrl+Alt+Shift+Z (Moonlight compatibility).
 */
export function isInputReleaseShortcut(event: Pick<KeyboardEvent, 'ctrlKey' | 'altKey' | 'shiftKey' | 'code'>): boolean {
  return Boolean(event.ctrlKey && event.altKey && event.shiftKey && (event.code === 'KeyR' || event.code === 'KeyZ'));
}

/** Detect what integrations this browser and context genuinely support. */
export function detectBrowserCapabilities(env: {
  isSecureContext?: boolean;
  navigator?: Partial<Navigator>;
  document?: Partial<Document>;
  window?: Record<string, unknown>;
} = globalThis as unknown as {
  isSecureContext?: boolean;
  navigator?: Partial<Navigator>;
  document?: Partial<Document>;
  window?: Record<string, unknown>;
}): WorkBrowserCapabilities {
  const secureContext = Boolean(env.isSecureContext);
  const nav = env.navigator;
  const doc = env.document;
  const clipboard = nav?.clipboard as { readText?: unknown; writeText?: unknown } | undefined;
  const mediaDevices = nav?.mediaDevices as { getUserMedia?: unknown } | undefined;
  return {
    secureContext,
    clipboardRead: secureContext && typeof clipboard?.readText === 'function',
    clipboardWrite: secureContext && typeof clipboard?.writeText === 'function',
    filePicker: typeof FileReader !== 'undefined',
    audioOutput: typeof HTMLVideoElement !== 'undefined' || typeof AudioContext !== 'undefined',
    microphone: secureContext && typeof mediaDevices?.getUserMedia === 'function',
    fullscreen: Boolean(doc?.fullscreenEnabled),
    pointerLock: typeof HTMLElement !== 'undefined' && 'requestPointerLock' in HTMLElement.prototype,
  };
}

/**
 * Compute the effective browser workstation controls by intersecting host grants
 * with real browser capabilities and enforcing view-only clamping.
 */
export function effectiveWorkCapabilities(
  role: WorkRole,
  host: WorkBrowserPermissions,
  browser: WorkBrowserCapabilities,
): EffectiveWorkCapabilities {
  const canControl = role === 'controller' && host.control;
  return {
    control: canControl,
    clipboardRead: canControl && host.clipboardRead && browser.clipboardRead,
    clipboardWrite: canControl && host.clipboardWrite && browser.clipboardWrite,
    filesRead: canControl && host.filesRead && browser.filePicker,
    filesWrite: canControl && host.filesWrite && browser.filePicker,
    playback: canControl && host.playback && browser.audioOutput,
    microphone: canControl && host.microphone && browser.microphone,
    handoff: host.handoff,
    manageAudience: canControl && host.manageAudience,
    restartWorkstation: canControl && host.restartWorkstation,
    endWorkstation: canControl && host.endWorkstation,
  };
}

export function isGrantExpired(grant: Pick<WorkAuthGrant, 'expiresAtMs'>, now = Date.now()): boolean {
  return !Number.isFinite(grant.expiresAtMs) || grant.expiresAtMs <= now;
}

export function isApprovalExpired(
  grant: Pick<WorkAuthGrant, 'approvalPending' | 'approvalExpiresAtMs'>,
  now = Date.now(),
): boolean {
  return (
    grant.approvalPending &&
    grant.approvalExpiresAtMs !== null &&
    (!Number.isFinite(grant.approvalExpiresAtMs) || grant.approvalExpiresAtMs <= now)
  );
}

export function remainingGrantSeconds(grant: Pick<WorkAuthGrant, 'expiresAtMs'>, now = Date.now()): number {
  if (!Number.isFinite(grant.expiresAtMs)) return 0;
  return Math.max(0, Math.floor((grant.expiresAtMs - now) / 1000));
}

export function remainingApprovalSeconds(
  grant: Pick<WorkAuthGrant, 'approvalPending' | 'approvalExpiresAtMs'>,
  now = Date.now(),
): number | null {
  if (!grant.approvalPending || grant.approvalExpiresAtMs === null || !Number.isFinite(grant.approvalExpiresAtMs)) {
    return null;
  }
  return Math.max(0, Math.floor((grant.approvalExpiresAtMs - now) / 1000));
}

/**
 * Checks whether the active workstation grant or its pending approval window has expired
 * in the current UI phase. Tracks both `approvalExpiresAtMs` and `expiresAtMs` while
 * approving, and `expiresAtMs` while connecting or streaming.
 */
export function checkWorkGrantExpiry(
  phase: WorkPhase,
  grant: Pick<WorkAuthGrant, 'expiresAtMs' | 'approvalPending' | 'approvalExpiresAtMs'> | null,
  now = Date.now(),
): 'approval-expired' | 'expired-grant' | null {
  if (!grant) return null;
  if (phase === 'approving' && isApprovalExpired(grant, now)) {
    return 'approval-expired';
  }
  if ((phase === 'approving' || phase === 'connecting' || phase === 'streaming') && isGrantExpired(grant, now)) {
    return 'expired-grant';
  }
  return null;
}

export function formatRemainingGrant(seconds: number): string {
  if (seconds <= 0) return 'Expired';
  const mins = Math.floor(seconds / 60);
  const secs = seconds % 60;
  if (mins >= 60) {
    const hours = Math.floor(mins / 60);
    const remMins = mins % 60;
    return `${hours}h ${remMins}m left`;
  }
  if (mins > 0) return `${mins}m ${String(secs).padStart(2, '0')}s left`;
  return `${secs}s left`;
}

function normalizePermissions(raw: unknown, role: WorkRole): WorkBrowserPermissions {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    return { ...EMPTY_WORK_PERMISSIONS };
  }
  const p = raw as Record<string, unknown>;
  const control = role === 'controller' && p.control === true;
  return {
    control,
    clipboardRead: control && (p.clipboard_read === true || p.clipboardRead === true),
    clipboardWrite: control && (p.clipboard_write === true || p.clipboardWrite === true),
    filesRead: control && (p.files_read === true || p.filesRead === true),
    filesWrite: control && (p.files_write === true || p.filesWrite === true),
    playback: control && p.playback === true,
    microphone: control && p.microphone === true,
    handoff: p.handoff === true,
    manageAudience: control && (p.manage_audience === true || p.manageAudience === true),
    restartWorkstation: control && (p.restart_workstation === true || p.restartWorkstation === true),
    endWorkstation: control && (p.end_workstation === true || p.endWorkstation === true),
  };
}

function normalizeDisplays(raw: unknown): WorkDisplayTarget[] {
  if (!Array.isArray(raw)) return [];
  const out: WorkDisplayTarget[] = [];
  for (const item of raw.slice(0, 16)) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const d = item as Record<string, unknown>;
    if (typeof d.id !== 'string' || !d.id.trim()) continue;
    const width = typeof d.width === 'number' && Number.isFinite(d.width) && d.width > 0 ? Math.round(d.width) : 1920;
    const height = typeof d.height === 'number' && Number.isFinite(d.height) && d.height > 0 ? Math.round(d.height) : 1080;
    out.push({
      id: d.id.trim(),
      label: typeof d.label === 'string' && d.label.trim() ? neutral(d.label.trim()) : `Display ${out.length + 1}`,
      width,
      height,
      primary: d.primary === true,
    });
  }
  return out;
}

function normalizePresentations(raw: unknown): WorkPresentationTarget[] {
  if (!Array.isArray(raw)) return [];
  const out: WorkPresentationTarget[] = [];
  for (const item of raw.slice(0, 32)) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const p = item as Record<string, unknown>;
    if (typeof p.id !== 'string' || !p.id.trim()) continue;
    const kind: WorkPresentationTarget['kind'] =
      p.kind === 'desktop' || p.kind === 'apps' || p.kind === 'single_app' ? p.kind : 'desktop';
    out.push({
      id: p.id.trim(),
      kind,
      label:
        typeof p.label === 'string' && p.label.trim()
          ? neutral(p.label.trim())
          : kind === 'desktop'
            ? 'Full workstation desktop'
            : kind === 'apps'
              ? 'Shared app windows'
              : 'Application window',
    });
  }
  return out;
}

export function normalizeAudience(raw: unknown): WorkAudienceMember[] {
  if (!Array.isArray(raw)) return [];
  const out: WorkAudienceMember[] = [];
  for (const item of raw.slice(0, 32)) {
    if (!item || typeof item !== 'object' || Array.isArray(item)) continue;
    const m = item as Record<string, unknown>;
    if (typeof m.id !== 'string' || !m.id.trim()) continue;
    out.push({
      id: m.id.trim(),
      name: typeof m.name === 'string' && m.name.trim() ? neutral(m.name.trim()) : 'Unnamed device',
      role: m.role === 'controller' ? 'controller' : 'viewer',
      path: m.path === 'lan' || m.path === 'wan' ? m.path : 'unknown',
      presentationLabel:
        typeof m.presentation_label === 'string' && m.presentation_label.trim()
          ? neutral(m.presentation_label.trim())
          : typeof m.presentationLabel === 'string' && m.presentationLabel.trim()
            ? neutral(m.presentationLabel.trim())
            : null,
    });
  }
  return out;
}

export function normalizeWorkAuthGrant(raw: unknown, now = Date.now()): WorkAuthGrant {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) {
    throw new SignallingError('The host returned an invalid workstation authorization.', 'invalid-grant');
  }
  const data = raw as Record<string, unknown>;
  const grantToken =
    typeof data.grant_token === 'string'
      ? data.grant_token.trim()
      : typeof data.grantToken === 'string'
        ? data.grantToken.trim()
        : '';
  const expiresAtMs =
    typeof data.expires_at_ms === 'number'
      ? data.expires_at_ms
      : typeof data.expiresAtMs === 'number'
        ? data.expiresAtMs
        : typeof data.expires_in_seconds === 'number' && Number.isFinite(data.expires_in_seconds) && data.expires_in_seconds > 0
          ? now + Math.round(data.expires_in_seconds * 1000)
          : 0;
  if (!grantToken || !Number.isFinite(expiresAtMs) || expiresAtMs <= now) {
    throw new SignallingError('The workstation authorization grant is missing or already expired.', 'expired-grant');
  }
  if (typeof data.generation !== 'number' || !Number.isSafeInteger(data.generation) || data.generation <= 0) {
    throw new SignallingError('The workstation authorization grant has an invalid generation.', 'invalid-generation');
  }
  const generation = data.generation;
  const approvalPending = data.approval_pending === true || data.approvalPending === true;
  const approvalExpiresAtMs =
    typeof data.approval_expires_at_ms === 'number' && Number.isFinite(data.approval_expires_at_ms)
      ? Math.trunc(data.approval_expires_at_ms)
      : typeof data.approvalExpiresAtMs === 'number' && Number.isFinite(data.approvalExpiresAtMs)
        ? Math.trunc(data.approvalExpiresAtMs)
        : typeof data.approval_expires_in_seconds === 'number' &&
            Number.isFinite(data.approval_expires_in_seconds) &&
            data.approval_expires_in_seconds > 0
          ? now + Math.round(data.approval_expires_in_seconds * 1000)
          : null;
  if (approvalPending && approvalExpiresAtMs !== null && approvalExpiresAtMs <= now) {
    throw new SignallingError('The workstation approval window has already expired.', 'approval-expired');
  }
  const role: WorkRole = data.role === 'controller' ? 'controller' : 'viewer';
  const displays = normalizeDisplays(data.displays);
  const presentations = normalizePresentations(data.presentations);
  const activeDisplayId =
    typeof data.active_display_id === 'string'
      ? data.active_display_id
      : typeof data.activeDisplayId === 'string'
        ? data.activeDisplayId
        : displays[0]?.id ?? null;
  const activePresentationId =
    typeof data.active_presentation_id === 'string'
      ? data.active_presentation_id
      : typeof data.activePresentationId === 'string'
        ? data.activePresentationId
        : presentations[0]?.id ?? null;
  const affectedApps = Array.isArray(data.affected_apps ?? data.affectedApps)
    ? ((data.affected_apps ?? data.affectedApps) as unknown[])
        .filter((item): item is string => typeof item === 'string' && item.trim().length > 0)
        .map((item) => neutral(item.trim()))
        .slice(0, 64)
    : [];
  return {
    grantToken,
    expiresAtMs: Math.trunc(expiresAtMs),
    hostName:
      typeof data.host_name === 'string' && data.host_name.trim()
        ? neutral(data.host_name.trim())
        : typeof data.hostName === 'string' && data.hostName.trim()
          ? neutral(data.hostName.trim())
          : 'This PC',
    generation,
    role,
    deviceName:
      typeof data.device_name === 'string' && data.device_name.trim()
        ? neutral(data.device_name.trim())
        : typeof data.deviceName === 'string' && data.deviceName.trim()
          ? neutral(data.deviceName.trim())
          : 'Browser workstation',
    path: data.path === 'lan' || data.path === 'wan' ? data.path : 'unknown',
    permissions: normalizePermissions(data.permissions, role),
    displays,
    presentations,
    activeDisplayId,
    activePresentationId,
    audience: normalizeAudience(data.audience),
    affectedApps,
    approvalRequired: data.approval_required === true || data.approvalRequired === true,
    approvalPending,
    approvalExpiresAtMs,
  };
}

/**
 * Authorize a browser workstation session via `/work/auth`.
 * Uses `credentials: 'omit'` so admin-console cookies are never sent or accepted as workstation authority.
 */
export async function authorizeWorkSession(
  request: WorkAuthRequest,
  fetcher: typeof fetch = globalThis.fetch,
  endpoint = WORK_AUTH_ENDPOINT,
): Promise<WorkAuthGrant> {
  const code = request.code.trim();
  const deviceName = request.deviceName.trim();
  if (!code) {
    throw new SignallingError('Enter a workstation authorization code from the PC owner.', 'missing-code');
  }
  if (!deviceName) {
    throw new SignallingError('Enter a name for this browser session so the PC owner recognizes it.', 'missing-name');
  }

  let response: Response;
  try {
    response = await fetcher(endpoint, {
      method: 'POST',
      credentials: 'omit',
      cache: 'no-store',
      headers: {
        'Content-Type': 'application/json',
        Accept: 'application/json',
      },
      body: JSON.stringify({
        code,
        device_name: deviceName,
        requested_role: request.requestedRole,
      }),
    });
  } catch (error) {
    throw new SignallingError(
      `Could not reach the workstation host (${error instanceof Error ? error.message : String(error)}).`,
      'network-unreachable',
    );
  }

  const text = await response.text();
  let parsed: Record<string, unknown> | null = null;
  try {
    parsed = text ? (JSON.parse(text) as Record<string, unknown>) : null;
  } catch {
    parsed = null;
  }

  if (!response.ok) {
    const codeStr = typeof parsed?.code === 'string' ? parsed.code : `http-${response.status}`;
    const rawMsg =
      typeof parsed?.error === 'string'
        ? parsed.error
        : typeof parsed?.message === 'string'
          ? parsed.message
          : response.status === 401 || response.status === 403
            ? 'Workstation authorization was denied. Admin-console cookies and guest links are never accepted for Work.'
            : `Workstation authorization failed (HTTP ${response.status}).`;
    throw new SignallingError(neutral(rawMsg), codeStr);
  }

  return normalizeWorkAuthGrant(parsed);
}

/** Map a workstation refusal or ending code to actionable recovery copy. */
export function describeWorkEnding(code: string, rawMessage?: string): WorkEnding {
  const cleaned = rawMessage ? neutral(rawMessage.trim()) : '';
  switch (code) {
    case 'disconnected':
      return {
        code,
        message: cleaned || 'You disconnected from the workstation. Your apps and documents stay running on the PC.',
        recoverable: true,
        recoveryStep: 'Reconnect with a valid workstation authorization when you are ready to resume.',
        workstationPreserved: true,
      };
    case 'workstation-ended':
      return {
        code,
        message: cleaned || 'The workstation session was signed out and ended.',
        recoverable: false,
        recoveryStep: 'Request a new workstation authorization on the PC to start a fresh session.',
        workstationPreserved: false,
      };
    case 'workstation-restarting':
      return {
        code,
        message: cleaned || 'The workstation session is restarting. The PC itself was not rebooted.',
        recoverable: true,
        recoveryStep: 'Wait a moment, then re-authorize to attach to the new workstation generation.',
        workstationPreserved: false,
      };
    case 'expired-grant':
    case 'grant-expired':
      return {
        code: 'expired-grant',
        message: cleaned || 'Your workstation authorization grant expired.',
        recoverable: true,
        recoveryStep: 'Request a fresh authorization code and sign in again to resume.',
        workstationPreserved: true,
      };
    case 'approval-declined':
      return {
        code,
        message: cleaned || 'The PC owner declined this workstation attachment.',
        recoverable: false,
        recoveryStep: 'Confirm access with the PC owner before requesting authorization again.',
        workstationPreserved: true,
      };
    case 'approval-expired':
      return {
        code,
        message: cleaned || 'The approval request timed out before the PC owner responded.',
        recoverable: true,
        recoveryStep: 'Confirm the PC owner is ready, then request a fresh workstation authorization code.',
        workstationPreserved: true,
      };
    case 'invalid-generation':
    case 'stale-generation':
      return {
        code,
        message: cleaned || 'This authorization does not match the active workstation generation.',
        recoverable: true,
        recoveryStep: 'Request a fresh authorization code from the PC owner to attach to the current workstation.',
        workstationPreserved: true,
      };
    case 'wan-denied':
      return {
        code,
        message: cleaned || 'Internet access is not granted for this workstation authorization.',
        recoverable: false,
        recoveryStep: 'Connect on the local network, or ask the PC owner to grant internet Work access.',
        workstationPreserved: true,
      };
    case 'isolation-lost':
      return {
        code,
        message: cleaned || 'Workstation isolation checks failed. Media and input were stopped immediately.',
        recoverable: false,
        recoveryStep: 'Check Workstations readiness on the PC before reconnecting.',
        workstationPreserved: false,
      };
    case 'handoff-replaced':
      return {
        code,
        message: cleaned || 'Another authorized device took control of the workstation.',
        recoverable: true,
        recoveryStep: 'Use Continue here after re-authorizing if you need to reclaim control.',
        workstationPreserved: true,
      };
    case 'revoked':
      return {
        code,
        message: cleaned || 'Workstation access was revoked by the PC owner.',
        recoverable: false,
        recoveryStep: 'Ask the PC owner to grant Work access again in Rubylight Workstations.',
        workstationPreserved: true,
      };
    default:
      return {
        code: code || 'connection-lost',
        message: cleaned || 'The workstation connection closed unexpectedly. Your apps remain on the PC.',
        recoverable: true,
        recoveryStep: 'Check your network connection and reconnect, or inspect Diagnostics for details.',
        workstationPreserved: true,
      };
  }
}

/** Build truthful connection & browser-capability diagnostics with actionable recovery steps. */
export function buildWorkDiagnostics(
  grant: WorkAuthGrant | null,
  browser: WorkBrowserCapabilities,
  effective: EffectiveWorkCapabilities | null,
  connectionState: string,
  now = Date.now(),
): WorkDiagnosticItem[] {
  const items: WorkDiagnosticItem[] = [];
  items.push({
    id: 'secure-context',
    label: 'Browser security context',
    state: browser.secureContext ? 'ok' : 'warn',
    detail: browser.secureContext
      ? 'Running in a secure context (HTTPS or localhost).'
      : 'Insecure HTTP context disables browser clipboard and microphone APIs.',
    recovery: browser.secureContext ? undefined : 'Open /work/ over HTTPS to use granted clipboard or microphone features.',
  });

  if (grant) {
    const remaining = remainingGrantSeconds(grant, now);
    items.push({
      id: 'grant',
      label: 'Workstation authorization grant',
      state: remaining <= 0 ? 'blocked' : remaining < 120 ? 'warn' : 'ok',
      detail:
        remaining <= 0
          ? 'Authorization grant has expired.'
          : `${grant.role === 'controller' ? 'Controller' : 'Viewer'} grant · Generation ${grant.generation} · ${formatRemainingGrant(remaining)}.`,
      recovery: remaining < 120 ? 'Re-authorize before the grant expires to avoid interruption.' : undefined,
    });
  } else {
    items.push({
      id: 'grant',
      label: 'Workstation authorization grant',
      state: 'info',
      detail: 'Not authorized yet. Admin-console cookies and guest links are never reused.',
    });
  }

  items.push({
    id: 'transport',
    label: 'Media transport',
    state: connectionState === 'connected' ? 'ok' : connectionState === 'failed' ? 'blocked' : 'info',
    detail: `WebRTC state: ${connectionState}.`,
    recovery:
      connectionState === 'failed'
        ? 'Check LAN/VPN reachability, UDP firewall rules, or verify that internet Work access is granted.'
        : undefined,
  });

  if (grant && effective) {
    const featureReport = (
      id: string,
      label: string,
      hostGranted: boolean,
      browserSupported: boolean,
      available: boolean,
    ): WorkDiagnosticItem => {
      if (available) {
        return { id, label, state: 'ok', detail: 'Granted by host and supported by this browser.' };
      }
      if (grant.role === 'viewer') {
        return { id, label, state: 'info', detail: 'Unavailable in view-only mode.' };
      }
      if (!hostGranted) {
        return { id, label, state: 'info', detail: 'Not granted by the PC owner for this workstation authorization.' };
      }
      if (!browserSupported) {
        return {
          id,
          label,
          state: 'warn',
          detail: 'Granted by host, but unsupported or blocked by this browser context.',
          recovery: 'Use a browser with HTTPS and grant the browser permission when prompted.',
        };
      }
      return { id, label, state: 'info', detail: 'Unavailable.' };
    };

    items.push(
      featureReport('playback', 'Audio playback', grant.permissions.playback, browser.audioOutput, effective.playback),
      featureReport('microphone', 'Microphone', grant.permissions.microphone, browser.microphone, effective.microphone),
      featureReport(
        'clipboard',
        'Clipboard integration',
        grant.permissions.clipboardRead || grant.permissions.clipboardWrite,
        browser.clipboardRead || browser.clipboardWrite,
        effective.clipboardRead || effective.clipboardWrite,
      ),
      featureReport(
        'files',
        'File transfer',
        grant.permissions.filesRead || grant.permissions.filesWrite,
        browser.filePicker,
        effective.filesRead || effective.filesWrite,
      ),
    );
  }

  items.push({
    id: 'taskbar',
    label: 'Native taskbar integration',
    state: 'info',
    detail: 'Browser sessions display the workstation surface without emulating a native taskbar. Use Nightjar desktop for native per-window taskbars.',
  });

  return items;
}

export interface WorkStreamCallbacks {
  onMedia: (stream: MediaStream) => void;
  onStateChange?: (state: string) => void;
  onApproved?: (grantPatch: Partial<WorkAuthGrant>) => void;
  onGrantUpdated?: (patch: Partial<WorkAuthGrant>) => void;
  onAudienceUpdated?: (audience: WorkAudienceMember[]) => void;
  onIndicatorsUpdated?: (indicators: Partial<WorkIndicators>) => void;
  onCursor?: (data: ArrayBuffer) => void;
  onClipboardText?: (text: string) => void;
  onFileOffer?: (offer: WorkFileOffer) => void;
  onFileTransferUpdate?: (update: WorkFileTransferUpdate) => void;
  onEnded?: (ending: WorkEnding) => void;
}

export interface WorkStreamConnectOptions {
  signal?: AbortSignal;
  now?: () => number;
}

const TERMINAL_SIGNAL_TYPES = new Set([
  'revoked',
  'approval-declined',
  'workstation-ended',
  'workstation-blocked',
]);

function terminalSignalError(message: Message): SignallingError {
  const code =
    typeof message.code === 'string' && message.code
      ? message.code
      : message.type === 'workstation-blocked'
        ? 'isolation-lost'
        : message.type;
  const reason = typeof message.message === 'string' && message.message.trim() ? message.message : undefined;
  return new SignallingError(reason ? neutral(reason.trim()) : describeWorkEnding(code).message, code);
}

function abortSignalError(reason: unknown): SignallingError {
  const code = typeof reason === 'string' && reason.trim() ? reason.trim() : 'cancelled';
  if (code === 'approval-expired' || code === 'expired-grant') {
    return new SignallingError(describeWorkEnding(code).message, code);
  }
  return new SignallingError('Workstation connection was cancelled.', code);
}

function bytesToBase64(bytes: Uint8Array): string {
  if (bytes.byteLength === 0) return '';
  let binary = '';
  const step = 0x8000;
  for (let i = 0; i < bytes.byteLength; i += step) {
    binary += String.fromCharCode(...bytes.subarray(i, i + step));
  }
  return btoa(binary);
}

function normalizeFileOffer(msg: Record<string, unknown>): WorkFileOffer | null {
  const transferId =
    typeof msg.transfer_id === 'string' && msg.transfer_id.trim()
      ? msg.transfer_id.trim()
      : typeof msg.transferId === 'string' && msg.transferId.trim()
        ? msg.transferId.trim()
        : typeof msg.id === 'string' && msg.id.trim()
          ? msg.id.trim()
          : '';
  if (!transferId) return null;

  const files: WorkFileOfferEntry[] = [];
  if (Array.isArray(msg.files)) {
    for (const rawEntry of msg.files.slice(0, 64)) {
      if (!rawEntry || typeof rawEntry !== 'object' || Array.isArray(rawEntry)) continue;
      const entry = rawEntry as Record<string, unknown>;
      if (typeof entry.name !== 'string' || !entry.name.trim()) continue;
      const size = typeof entry.size === 'number' && Number.isFinite(entry.size) && entry.size >= 0 ? Math.trunc(entry.size) : 0;
      files.push({
        name: neutral(entry.name.trim()),
        size,
        mime: typeof entry.mime === 'string' && entry.mime.trim() ? neutral(entry.mime.trim()) : undefined,
      });
    }
  } else if (typeof msg.name === 'string' && msg.name.trim()) {
    const size = typeof msg.size === 'number' && Number.isFinite(msg.size) && msg.size >= 0 ? Math.trunc(msg.size) : 0;
    files.push({
      name: neutral(msg.name.trim()),
      size,
      mime: typeof msg.mime === 'string' && msg.mime.trim() ? neutral(msg.mime.trim()) : undefined,
    });
  }
  if (files.length === 0) return null;
  const totalBytes =
    typeof msg.total_bytes === 'number' && Number.isFinite(msg.total_bytes) && msg.total_bytes >= 0
      ? Math.trunc(msg.total_bytes)
      : typeof msg.totalBytes === 'number' && Number.isFinite(msg.totalBytes) && msg.totalBytes >= 0
        ? Math.trunc(msg.totalBytes)
        : files.reduce((sum, item) => sum + item.size, 0);
  return { transferId, files, totalBytes };
}

function normalizeFileTransferState(type: string, rawState: unknown): WorkFileTransferState {
  if (type === 'file-transfer-complete' || type === 'file_transfer_complete') return 'completed';
  if (type === 'file-transfer-error' || type === 'file_transfer_error') return 'failed';
  if (
    rawState === 'offered' ||
    rawState === 'accepted' ||
    rawState === 'in_progress' ||
    rawState === 'completed' ||
    rawState === 'rejected' ||
    rawState === 'failed' ||
    rawState === 'cancelled'
  ) {
    return rawState;
  }
  return 'in_progress';
}

function normalizeFileTransferUpdate(type: string, msg: Record<string, unknown>): WorkFileTransferUpdate | null {
  const transferId =
    typeof msg.transfer_id === 'string' && msg.transfer_id.trim()
      ? msg.transfer_id.trim()
      : typeof msg.transferId === 'string' && msg.transferId.trim()
        ? msg.transferId.trim()
        : typeof msg.id === 'string' && msg.id.trim()
          ? msg.id.trim()
          : '';
  if (!transferId) return null;
  const bytesTransferred =
    typeof msg.bytes_transferred === 'number' && Number.isFinite(msg.bytes_transferred) && msg.bytes_transferred >= 0
      ? Math.trunc(msg.bytes_transferred)
      : typeof msg.bytesTransferred === 'number' && Number.isFinite(msg.bytesTransferred) && msg.bytesTransferred >= 0
        ? Math.trunc(msg.bytesTransferred)
        : undefined;
  const totalBytes =
    typeof msg.total_bytes === 'number' && Number.isFinite(msg.total_bytes) && msg.total_bytes >= 0
      ? Math.trunc(msg.total_bytes)
      : typeof msg.totalBytes === 'number' && Number.isFinite(msg.totalBytes) && msg.totalBytes >= 0
        ? Math.trunc(msg.totalBytes)
        : undefined;
  const name = typeof msg.name === 'string' && msg.name.trim() ? neutral(msg.name.trim()) : undefined;
  const message =
    typeof msg.message === 'string' && msg.message.trim()
      ? neutral(msg.message.trim())
      : typeof msg.error === 'string' && msg.error.trim()
        ? neutral(msg.error.trim())
        : undefined;
  return {
    transferId,
    state: normalizeFileTransferState(type, msg.state ?? msg.status),
    name,
    bytesTransferred,
    totalBytes,
    message,
  };
}

/**
 * Isolated WebRTC + signalling session for `/work/`.
 * Binds explicitly to one workstation grant token and nonzero generation.
 */
export class WorkStream implements SurfaceInputStream {
  private sig: Signalling | null = null;
  private pc: RTCPeerConnection | null = null;
  private input: RTCDataChannel | null = null;
  private control: RTCDataChannel | null = null;
  private controlChannels = new Set<RTCDataChannel>();
  private held = new Held();
  private moves = new MoveQueue(
    (message) => this.writeInput(message),
    () => this.input?.bufferedAmount ?? 0,
  );
  private connecting = true;
  private pendingTermination: SignallingError | null = null;
  private nextTransferSeq = 0;
  private closed = false;

  private constructor(
    private grant: WorkAuthGrant,
    private callbacks: WorkStreamCallbacks,
  ) {}

  static async connect(
    grant: WorkAuthGrant,
    callbacks: WorkStreamCallbacks,
    url = workSignalUrl(location),
    options?: WorkStreamConnectOptions,
  ): Promise<WorkStream> {
    const nowFn = options?.now ?? Date.now;
    const signal = options?.signal;
    if (!Number.isSafeInteger(grant.generation) || grant.generation <= 0) {
      throw new SignallingError('Workstation generation must be nonzero.', 'invalid-generation');
    }
    if (isApprovalExpired(grant, nowFn())) {
      throw new SignallingError(describeWorkEnding('approval-expired').message, 'approval-expired');
    }
    if (isGrantExpired(grant, nowFn())) {
      throw new SignallingError('Workstation authorization grant has expired.', 'expired-grant');
    }
    if (signal?.aborted) {
      throw abortSignalError(signal.reason);
    }

    const stream = new WorkStream({ ...grant }, callbacks);
    let rejectAbort: ((error: Error) => void) | null = null;
    const abortPromise = signal
      ? new Promise<never>((_, reject) => {
          rejectAbort = reject;
        })
      : null;
    const onAbort = () => {
      stream.teardown();
      rejectAbort?.(abortSignalError(signal?.reason));
    };
    signal?.addEventListener('abort', onAbort, { once: true });

    const raceAbort = <T>(promise: Promise<T>): Promise<T> =>
      abortPromise ? Promise.race([promise, abortPromise]) : promise;

    const computeWaitTimeoutMs = (pendingApproval: boolean): number => {
      const current = nowFn();
      const grantLeft = stream.grant.expiresAtMs - current;
      if (grantLeft <= 0) return 0;
      if (pendingApproval) {
        const approvalLeft =
          stream.grant.approvalExpiresAtMs !== null ? stream.grant.approvalExpiresAtMs - current : grantLeft;
        return Math.min(Math.max(0, Math.min(grantLeft, approvalLeft)), 2_147_483_647);
      }
      return Math.min(15_000, grantLeft);
    };

    try {
      const openTimeoutMs = Math.max(1, Math.min(15_000, computeWaitTimeoutMs(stream.grant.approvalPending)));
      const sig = await raceAbort(Signalling.openWith(url, [WORK_PROTOCOL], openTimeoutMs));
      if (signal?.aborted || stream.closed) {
        sig.close();
        throw abortSignalError(signal?.reason);
      }
      stream.sig = sig;

      sig.onclose = () => {
        if (stream.closed || stream.connecting) return;
        stream.teardown();
        callbacks.onEnded?.(describeWorkEnding('connection-lost', sig.closeReason || undefined));
      };

      sig.on((message) => stream.handleMessage(message));

      const authTimeoutMs = computeWaitTimeoutMs(stream.grant.approvalPending);
      if (authTimeoutMs <= 0) {
        const code = isApprovalExpired(stream.grant, nowFn()) ? 'approval-expired' : 'expired-grant';
        throw new SignallingError(describeWorkEnding(code).message, code);
      }

      const authReply = await raceAbort(
        sig.request(
          'work-authenticate',
          {
            grant_token: stream.grant.grantToken,
            generation: stream.grant.generation,
            role: stream.grant.role,
          },
          ['work-authenticated', 'offer', 'revoked', 'approval-declined', 'workstation-ended', 'workstation-blocked'],
          authTimeoutMs,
        ),
      );
      if (TERMINAL_SIGNAL_TYPES.has(authReply.type)) {
        throw terminalSignalError(authReply);
      }
      if (
        typeof authReply.generation === 'number' &&
        (authReply.generation <= 0 || authReply.generation !== stream.grant.generation)
      ) {
        throw new SignallingError('Workstation generation mismatch.', 'stale-generation');
      }
      if (Array.isArray(authReply.audience)) {
        callbacks.onAudienceUpdated?.(normalizeAudience(authReply.audience));
      }
      const stillPendingApproval =
        authReply.type === 'work-authenticated' &&
        (authReply.approval_pending === true || authReply.approvalPending === true);
      if (stream.grant.approvalPending && !stillPendingApproval) {
        const patch: Partial<WorkAuthGrant> = { approvalPending: false, approvalExpiresAtMs: null };
        stream.grant = { ...stream.grant, ...patch };
        callbacks.onApproved?.(patch);
      }

      await raceAbort(
        stream.startWebRtc(
          authReply,
          authReply.type === 'offer' ? authReply : undefined,
          computeWaitTimeoutMs,
          nowFn,
        ),
      );

      if (stream.pendingTermination) {
        throw stream.pendingTermination;
      }
      stream.connecting = false;
      return stream;
    } catch (error) {
      stream.teardown();
      if (signal?.aborted) {
        throw abortSignalError(signal.reason);
      }
      if (error instanceof SignallingError && !error.code) {
        if (isApprovalExpired(stream.grant, nowFn())) {
          throw new SignallingError(describeWorkEnding('approval-expired').message, 'approval-expired');
        }
        if (isGrantExpired(stream.grant, nowFn())) {
          throw new SignallingError(describeWorkEnding('expired-grant').message, 'expired-grant');
        }
      }
      throw error;
    } finally {
      signal?.removeEventListener('abort', onAbort);
    }
  }

  private bindControlChannel(channel: RTCDataChannel) {
    this.controlChannels.add(channel);
    channel.onmessage = (event) => this.handleControlMessage(event.data);
    if (!this.control || this.control.readyState !== 'open' || channel.readyState === 'open') {
      this.control = channel;
    }
  }

  private handleControlMessage(rawData: unknown) {
    if (this.closed || typeof rawData !== 'string') return;
    let parsed: unknown;
    try {
      parsed = JSON.parse(rawData);
    } catch {
      return;
    }
    if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) return;
    const msg = parsed as Record<string, unknown>;
    const type = typeof msg.type === 'string' ? msg.type : '';
    if (!type) return;

    if (type === 'clipboard-text' || type === 'clipboard_text') {
      if (this.grant.role === 'controller' && this.grant.permissions.clipboardRead && typeof msg.text === 'string') {
        this.callbacks.onClipboardText?.(msg.text);
      }
      return;
    }

    if (type === 'file-offer' || type === 'file_offer') {
      if (this.grant.role === 'controller' && this.grant.permissions.filesRead) {
        const offer = normalizeFileOffer(msg);
        if (offer) this.callbacks.onFileOffer?.(offer);
      }
      return;
    }

    if (
      type === 'file-transfer-update' ||
      type === 'file_transfer_update' ||
      type === 'file-transfer-status' ||
      type === 'file_transfer_status' ||
      type === 'file-transfer-ack' ||
      type === 'file_transfer_ack' ||
      type === 'file-transfer-complete' ||
      type === 'file_transfer_complete' ||
      type === 'file-transfer-error' ||
      type === 'file_transfer_error'
    ) {
      if (this.grant.role === 'controller' && (this.grant.permissions.filesRead || this.grant.permissions.filesWrite)) {
        const update = normalizeFileTransferUpdate(type, msg);
        if (update) this.callbacks.onFileTransferUpdate?.(update);
      }
    }
  }

  private async startWebRtc(
    authReply: Message,
    preOffer: Message | undefined,
    computeWaitTimeoutMs: (pendingApproval: boolean) => number,
    nowFn: () => number,
  ) {
    const iceServers = Array.isArray(authReply.iceServers) ? (authReply.iceServers as RTCIceServer[]) : [];
    const pc = new RTCPeerConnection({ iceServers });
    this.pc = pc;
    const media = new MediaStream();
    this.callbacks.onMedia(media);

    pc.ontrack = (event) => {
      media.addTrack(event.track);
      this.callbacks.onMedia(media);
    };

    pc.onicecandidate = (event) => {
      if (event.candidate && this.sig && !this.sig.closed) {
        this.sig.send('ice-candidate', { candidate: event.candidate });
      }
    };

    pc.onconnectionstatechange = () => {
      this.callbacks.onStateChange?.(pc.connectionState);
      if (pc.connectionState === 'failed' || pc.connectionState === 'closed') {
        if (!this.closed && !this.connecting) {
          this.teardown();
          this.callbacks.onEnded?.(describeWorkEnding('connection-lost'));
        }
      }
    };

    pc.ondatachannel = (event) => {
      const channel = event.channel;
      if (channel.label === WORK_CONTROL_LABEL) {
        this.bindControlChannel(channel);
      } else if (channel.label === 'cursor') {
        channel.binaryType = 'arraybuffer';
        channel.onmessage = (msg) => {
          if (msg.data instanceof ArrayBuffer) this.callbacks.onCursor?.(msg.data);
        };
      }
    };

    if (this.grant.role === 'controller' && this.grant.permissions.control) {
      this.input = pc.createDataChannel(INPUT_LABEL, INPUT_OPTIONS);
    }
    this.bindControlChannel(pc.createDataChannel(WORK_CONTROL_LABEL, { ordered: true }));

    let offerMsg = preOffer;
    if (!offerMsg) {
      const offerTimeoutMs = computeWaitTimeoutMs(this.grant.approvalPending);
      if (offerTimeoutMs <= 0) {
        const code = isApprovalExpired(this.grant, nowFn()) ? 'approval-expired' : 'expired-grant';
        throw new SignallingError(describeWorkEnding(code).message, code);
      }
      offerMsg = await this.sig!.request(
        'work-attach',
        {
          generation: this.grant.generation,
          display_id: this.grant.activeDisplayId,
          presentation_id: this.grant.activePresentationId,
        },
        ['offer', 'revoked', 'approval-declined', 'workstation-ended', 'workstation-blocked'],
        offerTimeoutMs,
      );
      if (TERMINAL_SIGNAL_TYPES.has(offerMsg.type)) {
        throw terminalSignalError(offerMsg);
      }
      if (this.grant.approvalPending) {
        const patch: Partial<WorkAuthGrant> = { approvalPending: false, approvalExpiresAtMs: null };
        this.grant = { ...this.grant, ...patch };
        this.callbacks.onApproved?.(patch);
      }
    }
    await pc.setRemoteDescription({ type: 'offer', sdp: String(offerMsg.sdp ?? '') });
    const answer = await pc.createAnswer();
    await pc.setLocalDescription(answer);
    this.sig!.send('answer', { sdp: answer.sdp });
  }

  private handleMessage(message: Message) {
    if (this.closed) return;
    if (message.type === 'ice-candidate' && message.candidate && this.pc) {
      void this.pc.addIceCandidate(message.candidate as RTCIceCandidateInit).catch(() => {});
    } else if (message.type === 'audience-updated') {
      this.callbacks.onAudienceUpdated?.(normalizeAudience(message.audience));
    } else if (message.type === 'presentation-changed') {
      this.callbacks.onGrantUpdated?.({
        activeDisplayId: typeof message.display_id === 'string' ? message.display_id : this.grant.activeDisplayId,
        activePresentationId:
          typeof message.presentation_id === 'string' ? message.presentation_id : this.grant.activePresentationId,
      });
    } else if (message.type === 'indicators-updated') {
      this.callbacks.onIndicatorsUpdated?.({
        microphoneActive: message.microphone_active === true,
        recordingActive: message.recording_active === true,
        sharingDesktop: message.sharing_desktop === true,
      });
    } else if (TERMINAL_SIGNAL_TYPES.has(message.type)) {
      const error = terminalSignalError(message);
      if (this.connecting) {
        this.pendingTermination = error;
        return;
      }
      this.teardown();
      this.callbacks.onEnded?.(describeWorkEnding(error.code, error.message));
    }
  }

  private writeInput(message: InputMessage) {
    if (this.grant.role !== 'controller' || !this.grant.permissions.control) return;
    if (this.input?.readyState !== 'open') return;
    this.input.send(JSON.stringify(message));
  }

  send(message: InputMessage | null) {
    if (!message || this.grant.role !== 'controller' || !this.grant.permissions.control) return;
    this.held.track(message);
    this.moves.push(message);
  }

  releaseAll() {
    this.moves.clear();
    for (const message of this.held.releaseAll()) {
      this.writeInput(message);
    }
  }

  async getStats(): Promise<RTCStatsReport | null> {
    if (!this.pc || this.closed) return null;
    try {
      return await this.pc.getStats();
    } catch {
      return null;
    }
  }

  private sendWorkCommand(type: string, fields: Record<string, unknown> = {}) {
    if (this.closed || !this.sig || this.sig.closed) return;
    this.sig.send(type, { generation: this.grant.generation, ...fields });
  }

  switchDisplay(displayId: string) {
    this.sendWorkCommand('work-switch-display', { display_id: displayId });
  }

  switchPresentation(presentationId: string) {
    this.sendWorkCommand('work-switch-presentation', { presentation_id: presentationId });
  }

  requestHandoff() {
    this.releaseAll();
    this.sendWorkCommand('work-handoff');
  }

  removeViewer(visitId: string) {
    this.sendWorkCommand('work-remove-viewer', { visit_id: visitId });
  }

  revokeViewer(visitId: string) {
    this.sendWorkCommand('work-revoke-viewer', { visit_id: visitId });
  }

  sendClipboardText(text: string) {
    if (this.control?.readyState === 'open' && this.grant.permissions.clipboardWrite) {
      this.control.send(JSON.stringify({ type: 'clipboard_write', text }));
    }
  }

  requestClipboardText() {
    if (this.control?.readyState === 'open' && this.grant.permissions.clipboardRead) {
      this.control.send(JSON.stringify({ type: 'clipboard_read' }));
    }
  }

  /**
   * Sends a file over the ordered `work-control` datachannel as framed, chunked messages:
   * `file_transfer_start`, 0..N `file_transfer_chunk` frames, and `file_transfer_end`.
   */
  async sendFile(
    file: WorkFileSendInput,
    onProgress?: (update: WorkFileTransferUpdate) => void,
    chunkBytes = WORK_FILE_CHUNK_BYTES,
  ): Promise<WorkFileSendResult> {
    if (this.grant.role !== 'controller' || !this.grant.permissions.filesWrite) {
      throw new SignallingError('File uploads are not granted for this workstation session.', 'files-write-denied');
    }
    if (this.closed || !this.control || this.control.readyState !== 'open') {
      throw new SignallingError('Workstation control channel is not open.', 'control-channel-closed');
    }
    if (!Number.isFinite(file.size) || file.size < 0 || file.size > WORK_FILE_MAX_BYTES) {
      throw new SignallingError('Selected file exceeds the workstation transfer size limit.', 'file-too-large');
    }
    const effectiveChunkBytes = Math.max(1024, Math.min(Math.trunc(chunkBytes), WORK_FILE_CHUNK_BYTES));
    const name = file.name.trim() || 'file';
    const transferId = `wf-${this.grant.generation}-${++this.nextTransferSeq}`;

    const buffer = await file.arrayBuffer();
    const bytes = new Uint8Array(buffer);
    if (bytes.byteLength > WORK_FILE_MAX_BYTES) {
      throw new SignallingError('Selected file exceeds the workstation transfer size limit.', 'file-too-large');
    }
    if (this.closed || !this.control || this.control.readyState !== 'open') {
      throw new SignallingError('Workstation control channel closed before transfer started.', 'control-channel-closed');
    }

    const channel = this.control;
    const totalChunks = bytes.byteLength === 0 ? 0 : Math.ceil(bytes.byteLength / effectiveChunkBytes);
    channel.send(
      JSON.stringify({
        type: 'file_transfer_start',
        transfer_id: transferId,
        generation: this.grant.generation,
        name,
        size: bytes.byteLength,
        mime: file.type?.trim() || 'application/octet-stream',
        chunk_size: effectiveChunkBytes,
        total_chunks: totalChunks,
      }),
    );

    for (let seq = 0; seq < totalChunks; seq += 1) {
      if (this.closed || channel.readyState !== 'open') {
        throw new SignallingError('Workstation control channel closed during file transfer.', 'control-channel-closed');
      }
      if ((channel.bufferedAmount ?? 0) > WORK_FILE_HIGH_WATER_BYTES) {
        await this.waitForControlDrain(channel);
        if (this.closed || channel.readyState !== 'open') {
          throw new SignallingError('Workstation control channel closed during file transfer.', 'control-channel-closed');
        }
      }
      const offset = seq * effectiveChunkBytes;
      const slice = bytes.subarray(offset, Math.min(bytes.byteLength, offset + effectiveChunkBytes));
      channel.send(
        JSON.stringify({
          type: 'file_transfer_chunk',
          transfer_id: transferId,
          seq,
          total_chunks: totalChunks,
          offset,
          byte_length: slice.byteLength,
          data: bytesToBase64(slice),
        }),
      );
      onProgress?.({
        transferId,
        state: 'in_progress',
        name: neutral(name),
        bytesTransferred: offset + slice.byteLength,
        totalBytes: bytes.byteLength,
      });
    }

    if (this.closed || channel.readyState !== 'open') {
      throw new SignallingError('Workstation control channel closed before transfer completed.', 'control-channel-closed');
    }
    channel.send(
      JSON.stringify({
        type: 'file_transfer_end',
        transfer_id: transferId,
        total_chunks: totalChunks,
        total_bytes: bytes.byteLength,
      }),
    );

    return {
      transferId,
      name,
      totalBytes: bytes.byteLength,
      totalChunks,
    };
  }

  private waitForControlDrain(channel: RTCDataChannel): Promise<void> {
    return new Promise((resolve) => {
      let settled = false;
      const done = () => {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        if ('removeEventListener' in channel && typeof channel.removeEventListener === 'function') {
          channel.removeEventListener('bufferedamountlow', done);
        }
        resolve();
      };
      const timer = setTimeout(done, 50);
      if ('addEventListener' in channel && typeof channel.addEventListener === 'function') {
        try {
          channel.bufferedAmountLowThreshold = WORK_FILE_HIGH_WATER_BYTES / 2;
        } catch {
          // Ignore readonly mock implementations.
        }
        channel.addEventListener('bufferedamountlow', done, { once: true });
      }
    });
  }

  setMicrophoneEnabled(enabled: boolean) {
    if (!this.grant.permissions.microphone) return;
    this.sendWorkCommand('work-microphone', { enabled });
  }

  /** Disconnect this browser attachment while leaving workstation apps running on the PC. */
  disconnect() {
    if (this.closed) return;
    this.releaseAll();
    try {
      this.sendWorkCommand('work-disconnect');
    } catch {
      // Socket already closing.
    }
    this.teardown();
  }

  /** Request a workstation-only restart (never reboots the PC). */
  restartWorkstation() {
    if (this.closed) return;
    this.releaseAll();
    this.sendWorkCommand('work-restart-session');
    this.teardown();
  }

  /** Confirmed sign-out of the workstation session. */
  endWorkstation() {
    if (this.closed) return;
    this.releaseAll();
    this.sendWorkCommand('work-end-session');
    this.teardown();
  }

  teardown() {
    if (this.closed) return;
    this.closed = true;
    this.releaseAll();
    this.input?.close();
    for (const channel of this.controlChannels) {
      channel.onmessage = null;
      channel.close();
    }
    this.controlChannels.clear();
    this.pc?.close();
    this.sig?.close();
    this.input = null;
    this.control = null;
    this.pc = null;
    this.sig = null;
  }
}
