import { defineConfig } from 'vite';
import { svelte } from '@sveltejs/vite-plugin-svelte';
import { texts } from './i18n/plugin.mjs';
import { linux, macos, targetDefines } from './vite.target';

// `npm run dev` proxies the API to a running host. The host only accepts
// writes from its own origin, so the proxy presents that origin.
const host = process.env.BUTTERPOLLO_HOST ?? 'https://localhost:47990';

export default defineConfig({
  define: targetDefines,
  plugins: [
    texts(),
    svelte(),
    // Linux staging and the macOS start check must not take the default console after a Windows build.
    (linux || macos) && {
      name: 'package-target',
      generateBundle() {
        this.emitFile({ type: 'asset', fileName: '.rubylight-target', source: linux ? 'linux' : 'macos' });
      },
    },
  ],
  build: {
    outDir: 'dist',
    assetsDir: 'assets',
    sourcemap: false,
    target: 'es2022',
  },
  server: {
    proxy: {
      '/api': { target: host, secure: false, changeOrigin: true, headers: { origin: host } },
    },
  },
});
