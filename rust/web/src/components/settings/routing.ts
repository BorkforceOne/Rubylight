// Host defaults as edited, before a game or device supplies its overrides.
import type { Config, Gpu, Metadata } from '../../lib/api';
import { nativeEncoders, toText, virtualDisplayUsed } from './values';

const clean = (value: unknown) => toText(value).trim();
const same = (a: unknown, b: string) => clean(a).toLowerCase() === b.toLowerCase();

const forcedVirtual = (values: Config) => /^(?:sunshine:virtual_display|virtual|virtual[_-]display)$/i.test(clean(values.output_name));

// Host-wide HDR and VSync controls also apply to physical streams or device-selected virtual displays.
export const virtualTuning = new Set(['virtual_display_d3d12', 'virtual_display_refresh']);

export function displayControl(key: string, values: Config, meta?: Metadata | null) {
  const virtual = virtualDisplayUsed(values);
  // Off still uses a virtual display on a headless PC or for an explicit virtual output.
  if (virtualTuning.has(key)) return virtual || forcedVirtual(values) || meta?.capture_status?.displays?.length === 0;
  const exclusive = virtual && values.virtual_display_layout === 'exclusive';
  const keep = same(values.dd_disconnect_behavior, 'keep_while_paused');
  switch (key) {
    case 'virtual_display_layout': return virtual;
    case 'dd_hold_layout_while_paused': return exclusive && keep;
    // Quick Suspend also uses this timeout, independently of disconnect behavior.
    case 'dd_paused_virtual_display_timeout_secs':
      return same(values.quick_suspend, 'manual') || (keep && (!exclusive || values.dd_hold_layout_while_paused === true));
    default: return true;
  }
}

export function recoveryBeside(key: string, values: Config) {
  return (key === 'virtual_display_layout' && values.virtual_display_layout === 'exclusive')
    || (key === 'dd_configuration_option' && values.dd_configuration_option === 'ensure_only_display')
    || key === 'dd_hold_layout_while_paused';
}

export function restoreChord(value: unknown) {
  const tokens = clean(value).replace(/^"|"$/g, '').split(/[+|,;\s]+/).filter(Boolean);
  const key = tokens.find(token => {
    const code = token.replace(/^vk_/i, '');
    return /^(?:f(?:[1-9]|1\d|2[0-4])|[a-z])$/i.test(code)
      || (/^(?:\d+|0x[\da-f]+)$/i.test(code) && Number(code) > 0 && Number(code) <= 255);
  });
  if (!key) return '';
  const mods = tokens.filter(token => /^(ctrl|control|alt|shift|win|windows|meta|default|none|off|disabled)$/i.test(token));
  return [...(mods.length ? mods : ['default'])
    .filter(token => !/^(none|off|disabled)$/i.test(token))
    .map(token => /^default$/i.test(token) ? 'Ctrl+Alt+Shift' : token), key].join('+');
}

// Windows' performance ranking isn't in metadata. Leave ties on Automatic.
function automaticGpu(cards: Gpu[], owner: Gpu | undefined, bound: boolean) {
  if (bound || cards.length < 2) return owner ?? cards[0];
  const preferred = cards.filter(card => card.vendor === 0x1002 || card.vendor === 0x10de);
  if (owner && preferred.includes(owner)) return owner;
  if (preferred.length === 1) return preferred[0];
  return preferred.length ? undefined : owner;
}

export function pictureRoute(values: Config, meta?: Metadata | null) {
  const status = meta?.capture_status;
  const displays = status?.displays;
  const configured = values.virtual_display_mode || meta?.features?.virtual_display_os != null
    ? virtualDisplayUsed(values) : status?.virtual_display_configured;
  const output = clean(values.output_name);
  const forced = forcedVirtual(values);
  const virtual = forced || (meta?.virtual_display?.ready !== false && (displays?.length === 0 || configured));
  const display = virtual ? undefined : displays?.find(d => output
    ? same(d.display_name, output) || same(d.device_id, output) : d.primary);
  const window = values.capture_window === 'window' || values.capture_window === 'window_focus';
  const capture = window ? 'wgc' : values.capture !== 'auto' ? clean(values.capture)
    : virtual == null ? 'auto' : virtual ? 'idd-push' : 'wgc';
  const id = clean(values.adapter_pnp_id);
  const name = clean(values.adapter_name);
  const cards = meta?.gpu_error ? null : meta?.gpus;
  const pinned = cards?.find(card => id ? same(card.pnp_id, id) : same(card.name, name));
  const missing = !!(cards && (id || name) && !pinned && (!id || cards.every(card => card.pnp_id)));
  const owner = display ? cards?.find(card => same(card.name, display.adapter)) : undefined;
  const card = id || name ? pinned : automaticGpu(cards ?? [], owner, capture === 'ddx');
  const native = nativeEncoders(card ? [card] : [], '');
  return {
    window, capture, missing,
    display: virtual ? 'Virtual display' : virtual == null ? 'Automatic'
      : display?.friendly_name || display?.display_name || output || (displays?.length === 0 ? 'Unavailable' : 'Primary display'),
    gpu: card?.name || name || id || 'Automatic',
    encoder: values.encoder === 'auto' ? native[0] ?? 'auto' : clean(values.encoder),
  };
}

export function audioRoute(values: Config, meta?: Metadata | null) {
  const output = clean(values.audio_sink);
  const sink = clean(values.virtual_sink);
  const captureOnly = output && values.audio_sink_capture_only;
  const label = (value: string) => meta?.audio_sinks?.find(device =>
    [device.id, device.name, device.description, device.adapter].some(field => same(field, value)))?.name || value;
  // audio_route/snapshot.rs selects the PC output first for host playback.
  const pc = output ? label(output) : 'System default';
  const automatic = meta?.audio_sinks?.find(device => device.virtual_sink);
  const quiet = sink ? label(sink) : captureOnly ? pc : automatic?.name || 'Automatic';
  return { pc, quiet, explicit: !!sink };
}
