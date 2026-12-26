// Home guides the person at this PC. Only a paired device can start its own stream.
import { PERM, type App, type Client } from '../../lib/api';
import type { Check } from '../../lib/host-readiness';
import { macHost } from '../../lib/platform';
import { settingLink } from '../../lib/quick-switch';

const settings: Readonly<Record<string, string>> = {
  encoder: 'encoder',
  'virtual-display': 'virtual_display_mode',
  capture: 'output_name',
};

/** Open the affected setting directly. Some checks point at a whole panel. */
export function checkLink(check: Check): string | undefined {
  // A Mac streams what plays on any output: there is none to choose.
  if (check.id === 'audio' && macHost && check.state !== 'Off') return check.href;
  const key = check.id === 'audio' ? (check.state === 'Off' ? 'stream_audio' : 'audio_sink') : settings[check.id];
  return key ? settingLink(key) : check.href;
}

export type GameAccess = 'ready' | 'browser' | 'restricted' | 'disabled' | 'missing' | 'unknown';

/** Pairing alone is insufficient. Work grants never enter this decision. */
export function gameAccess(clients: readonly Client[]): GameAccess {
  if (!clients.length) return 'missing';
  const enabled = clients.filter((client) => client.enabled);
  if (!enabled.length) return 'disabled';
  const launch = enabled.filter((client) => (client.perm & PERM.LAUNCH_APPS) !== 0);
  if (!launch.length) return 'restricted';
  return launch.some((client) => !client.webrtc) ? 'ready' : 'browser';
}

export interface GameStep {
  heading: string;
  copy: string;
  action: string;
  href: string;
}

/** A reason and the next step for a paired PC after video and display checks. */
export function gameStep(access: GameAccess | null, apps: App[] | null): GameStep | null {
  if (!access) return null;
  switch (access) {
    case 'missing':
      return {
        heading: 'Pair a device',
        copy: 'No paired devices were found. Pair Nightjar or Moonlight to start a game.',
        action: 'Pair a device', href: '/devices?pair=qr',
      };
    case 'disabled':
      return {
        heading: 'Your devices are switched off',
        copy: 'In Devices, open the settings of a device you trust and turn on Allow this device to connect.',
        action: 'Open Devices', href: '/devices?view=paired',
      };
    case 'restricted':
      return {
        heading: 'Check game access',
        copy: 'No enabled device can start games. In Devices, review a trusted device’s permissions and choose Play games.',
        action: 'Review devices', href: '/devices?view=paired',
      };
    case 'unknown':
      return {
        heading: 'Can’t check game access',
        copy: 'Rubylight couldn’t read the paired devices. Try again or check them in Devices.',
        action: 'Open Devices', href: '/devices?view=paired',
      };
  }
  if (apps && !apps.some((app) => !app['not-installed'])) {
    return {
      heading: apps.length ? 'No installed games' : 'Your library is empty',
      copy: 'Install a game on this PC or add one in Games. It then shows on your paired device.',
      action: 'Open Games', href: '/library',
    };
  }
  return access === 'browser' ? {
    heading: 'Play from your browser',
    copy: 'Open Rubylight in the paired browser to choose a game. Pair Nightjar or Moonlight to use another device.',
    action: 'Pair a device', href: '/devices?pair=qr',
  } : null;
}
