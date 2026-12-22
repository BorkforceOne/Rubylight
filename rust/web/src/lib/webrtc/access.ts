// What the PC lets this device do, as the host's `capabilities` tell it (docs/webrtc.md, "The
// extensions object"). The page only shows it: the host checks each start and each input itself.
export type Access = { launch: boolean; keyboard: boolean; mouse: boolean; controllers: boolean };

/** A host that says nothing about it: the page offers everything, and the host refuses by itself. */
export const UNKNOWN_ACCESS: Access = { launch: true, keyboard: true, mouse: true, controllers: true };

/** The host's refusal of a start, word for word (`check` in rust/host/webrtc/src/session/actor.rs). */
export const MAY_NOT_START = 'This device may not start streams';

/** What the player can do about it. The names are the console's own (components/devices/access.ts). */
export const HOW_TO_PLAY = 'This device may not start games. In the Rubylight console on the PC, open Devices, choose this device and select Play games.';

/** Says which controls the host drops from this device; empty when it takes them all. */
export function droppedControls(access: Access): string {
  const names = [
    access.keyboard ? '' : 'keyboard',
    access.mouse ? '' : 'mouse',
    access.controllers ? '' : 'controller',
  ].filter(Boolean);
  if (!names.length) return '';
  const last = names.pop()!;
  return `The PC takes no ${names.length ? `${names.join(', ')} or ${last}` : last} input from this device. You can change that in the Rubylight console under Devices.`;
}
