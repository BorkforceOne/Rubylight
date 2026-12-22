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
export function droppedControls({ keyboard, mouse, controllers }: Access): string {
  if (keyboard && mouse && controllers) return '';
  const change = 'You can change that in the Rubylight console under Devices.';
  if (!keyboard && !mouse && !controllers) return `The PC takes no input from this device. ${change}`;
  const says = [];
  if (!keyboard) says.push('The PC takes no keyboard input from this device.');
  if (!mouse) says.push('The PC takes no mouse input from this device.');
  if (!controllers) says.push('The PC takes no controller input from this device.');
  return [...says, change].join(' ');
}
