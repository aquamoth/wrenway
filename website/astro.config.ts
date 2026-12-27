import tailwindcss from '@tailwindcss/vite'
import { defineConfig } from 'astro/config'

// Where the site is served, for absolute links (social pictures, canonical links): given when it is
// built, never written here, e.g. `SITE_URL=https://example.com pnpm build`. `BASE_PATH` when it
// isn't served from the root.
export default defineConfig({
  site: process.env.SITE_URL ?? 'http://localhost:4321',
  base: process.env.BASE_PATH ?? '/',
  trailingSlash: 'always',
  prefetch: { prefetchAll: true, defaultStrategy: 'hover' },
  vite: { plugins: [tailwindcss()] },
})
