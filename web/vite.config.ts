import { defineConfig } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'

// The running core that the dev server forwards the REST API and the live updates to.
// Start one with `cargo run -p wrenway-core`; point elsewhere with WRENWAY_CORE=http://host:port.
const core = process.env.WRENWAY_CORE ?? 'http://127.0.0.1:8780'

export default defineConfig({
  plugins: [react(), tailwindcss()],
  server: {
    // `ws: true` forwards the WebSocket at /api/v1/events too.
    proxy: { '/api': { target: core, ws: true } },
  },
})
