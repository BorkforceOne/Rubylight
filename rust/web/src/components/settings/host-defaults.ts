// The short list for everyday use. All settings and search still use the full catalog.
import type { Setting } from '../../lib/settings-types';
import { SETTING as PRESET } from '../../lib/stream-presets';
import { presetOutcome } from '../../lib/schema/main';

export const hostSections = [
  { id: 'pc', title: 'General', short: 'PC', icon: 'drive', keys: ['sunshine_name'] },
  { id: 'picture', title: 'Display', short: 'Display', icon: 'monitor', keys: ['virtual_display_mode', 'dd_resolution_option', 'virtual_display_layout'] },
  { id: 'video', title: 'Video quality', short: 'Video', icon: 'film', keys: [PRESET] },
  { id: 'sound', title: 'Audio', short: 'Audio', icon: 'sound', keys: ['stream_audio', 'stream_mic'] },
  { id: 'network', title: 'Network & access', short: 'Access', icon: 'devices', keys: ['enable_pairing'] },
] as const;

// Keep the catalog controls, host-specific display advice and details. Describe
// the effect once, beside the control, instead of adding notes below the row.
export function conciseDefault(setting: Setting, preset: string): Setting {
  switch (setting.key) {
    case 'sunshine_name':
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
