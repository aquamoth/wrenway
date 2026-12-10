import fs from 'node:fs'
import os from 'node:os'
import path from 'node:path'
import { defineConfig, type ServerOptions } from 'vite'
import react from '@vitejs/plugin-react'
import tailwindcss from '@tailwindcss/vite'
import { notices } from './notices.ts'
import { tabler } from './tabler.ts'

// The running core that the dev server forwards the REST API and the live updates to, over HTTPS.
// Start one with `cargo run -p wrenway-core`; point elsewhere with WRENWAY_CORE=https://host:port.
const core = process.env.WRENWAY_CORE ?? 'https://127.0.0.1:8443'
// That core's store, as given to it with --db (the core's own default otherwise: %LOCALAPPDATA% on
// Windows, the XDG state directory elsewhere). The core keeps its certificate next to it.
const state =
  process.platform === 'win32'
    ? process.env.LOCALAPPDATA || os.tmpdir()
    : process.env.XDG_STATE_HOME || path.join(os.homedir(), '.local', 'state')
const db = process.env.WRENWAY_DB ?? path.join(state, 'wrenway', 'store.sqlite')

export default defineConfig(({ command }) => ({
  plugins: [react(), tailwindcss(), tabler(), notices(['@tabler/icons'])],
  // `vite build` needs no core; only the dev server does.
  server: command === 'serve' ? devServer() : undefined,
}))

/**
 * The dev server serves HTTPS with the core's own certificate and key, so the browser sees the
 * same certificate as on the core itself, and a Secure cookie works as it will on the appliance.
 * It forwards /api to the core, the WebSocket at /api/v1/events included, trusting only that
 * certificate.
 */
function devServer(): ServerOptions {
  const dir = path.dirname(db)
  const read = (file: string) => {
    try {
      return fs.readFileSync(path.join(dir, file), 'utf8')
    } catch {
      throw new Error(
        `No ${file} in ${dir}. Start the core once (cargo run -p wrenway-core): it makes its certificate on its first start. ` +
          'For a core started with another --db, set WRENWAY_DB to that file.',
      )
    }
  }
  const certificate = read('certificate.pem')
  return {
    https: { cert: certificate, key: read('private-key.pem') },
    proxy: { '/api': { target: core, ws: true, ca: certificate } },
  }
}
