// The device and game editors offer the same virtual displays and monitor layouts.
export const VIRTUAL_DISPLAY_MODES = [
  { value: 'disabled', label: 'Off, stream a monitor' },
  { value: 'per_client', label: 'One for each device' },
  { value: 'shared', label: 'One shared by all devices' },
];

export function virtualDisplayLayouts(target: 'app' | 'device') {
  return [
    {
      value: 'exclusive',
      label: 'Exclusive',
      hint: target === 'app'
        ? 'Turns off physical monitors while streaming this app so it opens on the virtual display, then restores them afterward.'
        : 'Turns off physical monitors while this device streams so games open on the virtual display, then restores them afterward.',
    },
    {
      value: 'extended',
      label: 'Extend — keep PC display primary',
      hint: 'Adds the virtual display beside your monitors while keeping your PC monitor as the main screen where games open.',
    },
    {
      value: 'extended_primary',
      label: 'Extend — make virtual display primary',
      hint: 'Keeps physical monitors on while making the virtual display the main screen so games open on the stream.',
    },
    {
      value: 'extended_isolated',
      label: 'Isolate — keep PC display primary',
      hint: 'Keeps your PC monitor as the main screen and places the virtual display out of cursor reach.',
    },
    {
      value: 'extended_primary_isolated',
      label: 'Isolate — make virtual display primary',
      hint: 'Makes the virtual display the main screen so games open on the stream, placed out of cursor reach from your monitors.',
    },
  ];
}
