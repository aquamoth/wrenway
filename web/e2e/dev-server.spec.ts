// The Vite dev server, for working on the web UI with hot reload: it serves the UI over HTTPS
// with the core's own certificate, and forwards the REST API and the live updates to the core.
import { spawn } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { freePort, until } from './ports'
import { expect, repo, test, vite as viteScript } from './testbed'

test('the Vite dev server serves the web UI over HTTPS and forwards the API and the live updates to the core, with the session cookie', async ({ testbed }, testInfo) => {
  await testbed.start()
  const port = await freePort()
  const log = fs.openSync(testInfo.outputPath('vite.log'), 'w')
  const vite = spawn(process.execPath, [viteScript, '--port', String(port), '--strictPort', '--host', '127.0.0.1'], {
    cwd: path.join(repo, 'web'),
    env: { ...process.env, WRENWAY_CORE: `https://127.0.0.1:${testbed.httpsPort}`, WRENWAY_DB: testbed.db },
    stdio: ['ignore', log, log],
  })
  try {
    // The browser pins the core's certificate, and Vite serves that same one.
    const page = await testbed.phone()
    await until('Vite to serve the web UI', async () => (await page.goto(`https://localhost:${port}/`))?.ok() ?? false)

    // Past the welcome and the check, then saving the password through Vite signs this browser in:
    // the cookie comes through the proxy.
    await page.getByRole('button', { name: 'Set up' }).click()
    await page.getByRole('button', { name: 'Continue without internet' }).click()
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Switches and access points' })).toBeVisible()
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
    expect((await testbed.get('/api/v1/devices')).status).toBe(401)

    // The cookie goes back through it too, with requests and with the live updates' WebSocket: a
    // reload, signed in, opens the wizard's Devices step, which follows the devices live.
    await page.reload()
    await expect(page.getByText('No devices yet.')).toBeVisible()
    await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
    await expect(page.getByRole('button', { name: /tablet/ })).toBeVisible()
    expect(await page.evaluate(async () => (await fetch('/api/v1/devices')).status)).toBe(200)
  } finally {
    vite.kill()
  }
})
