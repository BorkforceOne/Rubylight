// All four Vite entries share console modules, including routing and API clients.
export const linux = process.env.RUBYLIGHT_TARGET === 'linux';
export const macos = process.env.RUBYLIGHT_TARGET === 'macos';
export const targetDefines = { __RUBYLIGHT_LINUX__: linux, __RUBYLIGHT_MACOS__: macos };
