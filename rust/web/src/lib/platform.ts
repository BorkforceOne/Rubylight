// Match the console bundle to the host it ships with. Standalone tools read the Windows defaults.
declare const __RUBYLIGHT_LINUX__: boolean;
declare const __RUBYLIGHT_MACOS__: boolean;

export type HostPlatform = 'windows' | 'linux' | 'macos';
export const hostPlatform: HostPlatform = typeof __RUBYLIGHT_MACOS__ !== 'undefined' && __RUBYLIGHT_MACOS__ ? 'macos'
  : typeof __RUBYLIGHT_LINUX__ !== 'undefined' && __RUBYLIGHT_LINUX__ ? 'linux' : 'windows';
export const windowsHost = hostPlatform === 'windows';
export const linuxHost = hostPlatform === 'linux';
export const macHost = hostPlatform === 'macos';
/** File paths, quoting and folder pickers are the same on Linux and macOS, and neither has the Windows-only parts. */
export const posixHost = !windowsHost;

/** What a Mac host can't do yet. The host's own words where it has them. */
export const MAC_UNAVAILABLE = {
  browser: "Streaming to a browser isn't available on macOS yet. Use Nightjar or Moonlight.",
  clips: "Clips aren't available on macOS yet.",
  updates: "Updates aren't available on macOS yet.",
  work: "Work isn't available on macOS yet.",
  controllers: "Virtual controllers aren't available on macOS yet.",
  audio: "Sound isn't available on macOS yet; the stream is silent.",
  power: "Power controls aren't available on macOS yet.",
  usb: "USB devices aren't available on macOS yet.",
} as const;
