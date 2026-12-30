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
