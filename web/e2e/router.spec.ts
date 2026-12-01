// The Router's sheet at phone width, opened from its row on the Network tab: Restart, which asks once
// and reboots the box keeping everything, and the factory reset in its danger zone, which says what
// is lost, takes the admin password again, erases everything and powers the box off. On its next
// start the appliance is at first boot, with a new certificate.
import fs from 'node:fs'
import path from 'node:path'
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const LOST = "🔌 Can't reach the router · reconnecting…"

/** A signed-in phone on an activated appliance, with the Router's sheet open. */
async function routerSheet(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /Router/ }).click()
  await expect(page.getByRole('dialog', { name: 'Router' })).toBeVisible()
  return page
}

test('restart asks once, the box reboots, and the page carries on signed in once the router is back', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await routerSheet(testbed)
  const sheet = page.getByRole('dialog', { name: 'Router' })

  await sheet.getByRole('button', { name: 'Restart', exact: true }).click()
  await expect(sheet.getByRole('button', { name: 'Restart now' })).toBeVisible()
  await sheet.getByRole('button', { name: 'Cancel' }).click()
  await expect(sheet.getByRole('button', { name: 'Restart now' })).toHaveCount(0)
  expect(JSON.parse(await testbed.sim('show')).reboots, 'Cancel restarts nothing').toBe(0)
  await sheet.getByRole('button', { name: 'Restart', exact: true }).click()
  await sheet.getByRole('button', { name: 'Restart now' }).click()

  await expect(sheet, 'restarting leaves the sheet').toBeHidden()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reboots).toBe(1)
  // The simulated box's HAL started afresh, and the core handed it everything again.
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability).not.toBeNull()
  // On a box the restart stops the core too, and it starts again with the box; here the test does it.
  await testbed.stopCore()
  const status = page.getByRole('status')
  await expect(status).toHaveText(LOST, { timeout: 5_000 })
  await testbed.startCore()
  await expect(status).toHaveText('✅ Connected again')
  await expect(page.getByRole('heading', { name: 'Network', level: 1 }), 'still signed in, on the same tab').toBeVisible()
  const { status: history } = await testbed.get('/api/v1/revisions')
  expect(history).toBe(200)
  const revisions = ((await testbed.get('/api/v1/revisions')).body as { items: unknown[] }).items
  expect(revisions, 'a restart is no revision: History has only Activate').toHaveLength(1)
})

test('a factory reset says what is lost, takes the password again, erases everything and powers the box off; it starts at first boot', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  const certificate = testbed.certificate()
  const page = await routerSheet(testbed)
  const sheet = page.getByRole('dialog', { name: 'Router' })
  const zone = sheet.getByRole('region', { name: 'Danger zone' })
  await expect(zone).toContainText('configuration, accounts, sessions, agent grants, certificate, logs and statistics')
  await expect(zone).toContainText('Only its installed version stays')

  await zone.getByRole('button', { name: 'Factory reset' }).click()
  const erase = sheet.getByRole('button', { name: /^Erase and shut down/ })
  await expect(erase).toHaveText('Erase and shut down · needs the password')
  await expect(erase).toBeDisabled()
  const field = zone.getByLabel('Admin password')
  await field.fill('not-the-password')
  await erase.click()
  await expect(field, 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  expect((await testbed.get('/api/v1/setup')).status, 'nothing happened: the core serves on').toBe(200)
  await field.fill(PASSWORD)
  await erase.click()

  await expect(page.getByRole('heading', { name: 'Factory reset', level: 1 })).toBeVisible()
  await expect(page.getByText('The router is erasing everything, and then it shuts down.')).toBeVisible()
  expect(await testbed.simulatorStopped(), 'the box powered off').toBe(0)
  expect(await testbed.coreStopped(), 'the core stopped with it').toBe(0)
  await expect(page.getByRole('status'), 'losing the router is what the page expects: no banner').toHaveCount(0)
  const left = (name: string) => fs.existsSync(path.join(path.dirname(testbed.db), name))
  expect(['store.sqlite', 'certificate.pem', 'private-key.pem', 'factory-reset'].filter(left), 'the core erased its files').toEqual([])

  // The box is turned on again.
  await testbed.start()
  const setup = (await testbed.get('/api/v1/setup')).body as { status: { activated: boolean } }
  expect(setup.status.activated, 'first boot').toBe(false)
  expect(((await testbed.get('/api/v1/accounts')).body as { items: unknown[] }).items, 'no admin password').toEqual([])
  expect(testbed.certificate(), 'a new certificate').not.toEqual(certificate)
})
