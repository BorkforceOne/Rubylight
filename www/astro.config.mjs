// rubylight.de: static pages, no requests to other servers.
import { fileURLToPath } from 'node:url'
import sitemap from '@astrojs/sitemap'
import { defineConfig } from 'astro/config'

const repo = fileURLToPath(new URL('..', import.meta.url))
/** Pages marked noindex: the small print, and notes of versions nobody runs any more (src/pages/releases). */
const unlisted = /^https:\/\/rubylight\.de\/(privacy|legal|de\/datenschutz|de\/impressum|releases\/rubylight\/[2-6]\.[^/]*)\/$/

export default defineConfig({
  site: 'https://rubylight.de',
  trailingSlash: 'always',
  output: 'static',
  build: { format: 'directory', assets: 'a', inlineStylesheets: 'never' },
  compressHTML: true,
  // The plainest kind of AVIF: some iPhones leave others blank. npm run verify looks at every one.
  image: { service: { entrypoint: 'astro/assets/services/sharp', config: { avif: { chromaSubsampling: '4:2:0' } } } },
  devToolbar: { enabled: false },
  i18n: { defaultLocale: 'en', locales: ['en', 'de'], routing: { prefixDefaultLocale: false } },
  integrations: [sitemap({ i18n: { defaultLocale: 'en', locales: { en: 'en', de: 'de' } }, filter: (page) => !unlisted.test(page) })],
  vite: {
    resolve: { alias: { '@repo': repo } },
    server: { fs: { allow: [repo] } },
    build: { assetsInlineLimit: 0, target: 'es2022' },
  },
})
