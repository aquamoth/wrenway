import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

// PROTOTYPE: /stub reaches the AI-link stub (prototypes/ai-link-stub), so the page talks to it from its own origin, as
// the real web UI will on router.local. STUB_URL is where the stub listens.
export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    allowedHosts: true,
    proxy: {
      '/stub': {
        target: process.env.STUB_URL ?? 'https://localhost:8443',
        secure: false,
        changeOrigin: true,
        rewrite: (p) => p.replace(/^\/stub/, ''),
      },
    },
  },
})
