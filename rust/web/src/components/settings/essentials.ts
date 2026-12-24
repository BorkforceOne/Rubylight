// The settings Settings opens with, from MAIN_KEYS (settings.toml), worded for a short list. The
// categories and search still use the full catalog.
import type { ConfigValue } from '../../lib/api';
import { linuxHost } from '../../lib/platform';
import type { Setting } from '../../lib/settings-types';
import { SETTING as PRESET } from '../../lib/stream-presets';
import { MAIN_KEYS, onHome, presetOutcome, type VirtualDisplayDriver } from '../../lib/schema/main';

// Keep the catalog controls, host-specific display advice and details. Describe
// the effect once, beside the control, instead of adding notes below the row.
export function conciseDefault(setting: Setting, preset: string): Setting {
  switch (setting.key) {
    case 'sunshine_name':
      if (linuxHost) return setting;
      return { ...setting, description: 'The name devices see. Leave blank to use the Windows name.' };
    case 'dd_resolution_option':
      return { ...setting, description: 'Match the device or keep the PC’s resolution. Virtual screens match the device unless fixed.' };
    case 'virtual_display_layout':
      return { ...setting, description: 'Turn off the PC monitors while using a virtual screen, or leave them on.' };
    case PRESET:
      return { ...setting, description: presetOutcome(preset) ?? setting.description };
    case 'stream_audio':
      return { ...setting, description: 'Send sound from this PC to the streaming device.' };
    case 'stream_mic':
      return { ...setting, description: 'Allow the device to send its microphone audio to this PC.' };
    case 'enable_pairing':
      return { ...setting, description: 'Allow new devices to pair. Existing pairings stay active either way.' };
    default:
      return setting;
  }
}

/** The rows of Settings › Essentials, as this PC and its saved values make them read. */
export function essentialSettings(
  defaults: ReadonlyMap<string, Setting>,
  current: (setting: Setting) => ConfigValue,
  values: Record<string, ConfigValue>,
  preset: string,
  driver: VirtualDisplayDriver | undefined,
  applies: (key: string) => boolean,
): Setting[] {
  return MAIN_KEYS.map((key) => defaults.get(key))
    .filter((setting): setting is Setting => !!setting && applies(setting.key))
    .map((setting) => conciseDefault(onHome(setting, current(setting), values, driver), preset));
}
