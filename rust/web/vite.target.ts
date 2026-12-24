// All four Vite entries share console modules, including routing and API clients.
export const linux = process.env.RUBYLIGHT_TARGET === 'linux';
export const targetDefines = { __RUBYLIGHT_LINUX__: linux };
