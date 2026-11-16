// The Vite dev server, for working on the web UI with hot reload: it serves the UI over HTTPS
// with the core's own certificate, and forwards the REST API and the live updates to the core.
import { spawn } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { freePort, until } from './ports'
import { expect, repo, test } from './testbed'

test('the Vite dev server serves the web UI over HTTPS and forwards the API and the live updates to the core', async ({ testbed }, testInfo) => {
  await testbed.start()
  const port = await freePort()
  const log = fs.openSync(testInfo.outputPath('vite.log'), 'w')
  const vite = spawn(path.join(repo, 'web/node_modules/.bin/vite'), ['--port', String(port), '--strictPort', '--host', '127.0.0.1'], {
    cwd: path.join(repo, 'web'),
    env: { ...process.env, WRENWAY_CORE: `https://127.0.0.1:${testbed.httpsPort}`, WRENWAY_DB: testbed.db },
    stdio: ['ignore', log, log],
  })
  try {
    // The browser pins the core's certificate, and Vite serves that same one.
    const page = await testbed.phone()
    await until('Vite to serve the web UI', async () => (await page.goto(`https://localhost:${port}/#devices`))?.ok() ?? false)
    await expect(page.getByText('No devices yet.')).toBeVisible()

    await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')

    await expect(page.getByRole('button', { name: /tablet/ })).toBeVisible()
    expect(await page.evaluate(async () => (await fetch('/api/v1/devices')).status)).toBe(200)
  } finally {
    vite.kill()
  }
})
