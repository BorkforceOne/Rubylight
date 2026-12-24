// Match the console bundle to the host it ships with. Standalone tools read the Windows defaults.
declare const __RUBYLIGHT_LINUX__: boolean;
export const linuxHost = typeof __RUBYLIGHT_LINUX__ !== 'undefined' && __RUBYLIGHT_LINUX__;
