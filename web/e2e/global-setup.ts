// Once per run: build the core and the simulator, pick the port every test's core listens on,
// and start Vite with its forwarding pointed at that port. Returns the teardown.
import { execFileSync, spawn } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { freePort, until } from './ports'
import { repo } from './testbed'

export default async function globalSetup() {
  execFileSync('cargo', ['build', '--quiet', '--package', 'wrenway-core', '--package', 'wrenway-simulator'], {
    cwd: repo,
    stdio: 'inherit',
  })

  const corePort = await freePort()
  const uiPort = await freePort()
  const results = path.join(repo, 'test-results/e2e')
  fs.mkdirSync(results, { recursive: true })
  const log = fs.openSync(path.join(results, 'vite.log'), 'w')
  const vite = spawn(path.join(repo, 'web/node_modules/.bin/vite'), ['--port', String(uiPort), '--strictPort'], {
    cwd: path.join(repo, 'web'),
    env: { ...process.env, WRENWAY_CORE: `http://127.0.0.1:${corePort}` },
    stdio: ['ignore', log, log],
  })
  const uiUrl = `http://127.0.0.1:${uiPort}`
  await until('Vite to serve the web UI', async () => (await fetch(uiUrl)).ok)

  // Read by the testbed and the tests, in the worker processes started after this.
  process.env.WRENWAY_E2E_CORE_PORT = String(corePort)
  process.env.WRENWAY_E2E_UI_URL = uiUrl

  return async () => {
    vite.kill()
  }
}
