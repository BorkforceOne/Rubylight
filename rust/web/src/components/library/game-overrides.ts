/** Game-wide stream settings only. A device profile, launch command or file
 * rule must never be counted or cleared by resetting the game's defaults. */
import type { App } from '../../lib/api';
import { OVERRIDE_ALLOWED } from '../../lib/schema/overrides.gen';
import { flagValue, gameConfigKey } from './draft.svelte';
import { dropEarlier, earlierKeys, layerValues } from './earlier-overrides';
import { isSet } from './override-cascade';

const allowed = new Set(OVERRIDE_ALLOWED);

// The game editor and the per-device preview must resolve the same stored
// setting, including older apps that spell it out outside config-overrides.
export function gameLayer(app: App, deviceMode?: unknown) {
  const values = layerValues(app['config-overrides']);
  for (const [key, alias] of aliases) {
    // A device's own mode beats Display, but not a custom game override.
    if (key === 'virtual_display_mode' && isSet(deviceMode) && deviceMode !== 'global') continue;
    if (!isSet(values[key]) && isSet(app[alias])) values[key] = app[alias];
  }
  return values;
}

/** These have their own controls in the game editor, outside config-overrides. */
const streamFields = [
  'gamescope', 'virtual-display-mode', 'virtual-display-layout', 'display-output', 'dd-configuration-option', 'scale-factor',
  'capture-window', 'capture-window-exe', 'capture-window-title', 'capture-window-closed', 'capture-window-frame',
  'prefer-10bit-sdr', 'native-pen-touch', 'gamepad', 'frame-generation-mode', 'phase-lock',
  'play-audio-on-pc', 'audio-night-mode', 'audio-headphone-surround', 'couch-menu', 'couch-menu-open-with',
  'couch-menu-controller-chord', 'couch-menu-keyboard-chord', 'couch-menu-hold-ms', 'couch-menu-corner-hold-ms',
  'rtx-hdr', 'rtx-hdr-peak-brightness', 'rtx-hdr-sdr-brightness', 'rtx-hdr-contrast', 'rtx-hdr-saturation',
  'rtx-hdr-middle-gray', 'rtx-video', 'rtx-video-intensity', 'rtx-video-scale',
];
const aliases = new Map<string, string>();
for (const field of streamFields) {
  const key = gameConfigKey(field);
  if (key) aliases.set(key, field);
}
const optIns = ['virtual-display', 'virtual-screen', 'virtual-display-primary', 'use-app-identity', 'per-client-app-identity', 'gen1-framegen-fix'];

export function gameOverrides(app: App) {
  const keys = Object.entries(layerValues(app['config-overrides'])).filter(([key, value]) => (allowed.has(key) || earlierKeys.has(key)) && isSet(value)).map(([key]) => key);
  // Both windows need the display. Resetting stream preferences must keep that choice.
  const fields = streamFields.filter(key => isSet(app[key]) && !(app['split-games'] && key === 'capture-window'));
  for (const key of optIns) {
    if (flagValue(app[key], false)) fields.push(key);
  }
  const count = fields.length + keys.filter(key => !fields.includes(aliases.get(key) ?? '')).length;
  const label = count ? `${count} custom setting${count === 1 ? '' : 's'}` : 'Uses the default settings';
  return { keys, fields, count, label };
}

export function setGameOverride(app: App, key: string, value: string | number | boolean | undefined) {
  if (!allowed.has(key) && !(value === undefined && earlierKeys.has(key))) return;
  dropEarlier(app['config-overrides'], key);
  const alias = aliases.get(key);
  if (alias && isSet(app[alias])) {
    if (value === undefined) delete app[alias];
    else if (key !== 'virtual_display_mode' && !isSet(app['config-overrides']?.[key])) {
      app[alias] = value;
      return;
    }
  }
  if (value !== undefined) {
    app['config-overrides'] ??= {};
    app['config-overrides'][key] = value;
  } else if (app['config-overrides']) {
    delete app['config-overrides'][key];
    if (!Object.keys(app['config-overrides']).length) delete app['config-overrides'];
  }
}

export function resetGameOverrides(app: App) {
  const { keys, fields } = gameOverrides(app);
  for (const key of keys) setGameOverride(app, key, undefined);
  for (const key of fields) delete app[key];
}
