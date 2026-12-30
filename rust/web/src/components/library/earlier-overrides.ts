/**
 * Overrides an earlier release saved for a game or a device, read as the settings they are now.
 *
 * `dd_activate_virtual_display` forced a virtual display before 8.2.0. The host keeps the switch
 * in a layer that names no mode, because which display it means depends on the layers below, and
 * lets it win over a mode beside it that says Off.
 */
import { toBoolean } from '../settings/values';

type Overrides = Record<string, unknown>;

const MODE = 'virtual_display_mode';
const FORCED = 'dd_activate_virtual_display';
/** The keys that hold a layer's virtual display. */
export const VIRTUAL_DISPLAY_KEYS: readonly string[] = [MODE, FORCED];

// A partial choice in an older profile can depend on the layers below it.
// Keep it visible and removable without guessing its effective value.
const earlier: Record<string, readonly string[]> = {
  virtual_display_mode: [FORCED],
  dd_hdr_option: ['dd_hdr_request_override'],
  bitrate_adaptation: ['link_rate_adaptation', 'congestion_control'],
  packet_pacing: ['pacing_max_bitrate_kbps', 'host_adaptive_pacing', 'wireless_adaptive_pacing'],
  auto_dualsense_features: ['motion_as_ds4', 'touchpad_as_ds4'],
  nvenc_twopass: ['nvenc_high_refresh'],
};
export const earlierKeys = new Set(Object.values(earlier).flat());

/** A layer's stored overrides, as the console shows them. */
export function layerValues(stored: Readonly<Overrides> | null | undefined): Overrides {
  const values: Overrides = { ...stored };
  const own = values[MODE];
  if (toBoolean(values[FORCED]) && (own === undefined || own === null || own === '')) values[MODE] = 'per_client';
  delete values[FORCED];
  return values;
}

/** Removes what an earlier release saved for `key`: a choice made now replaces it. */
export function dropEarlier(stored: Overrides | undefined, key: string) {
  if (stored && Object.hasOwn(earlier, key)) {
    for (const old of earlier[key]!) delete stored[old];
  }
}
