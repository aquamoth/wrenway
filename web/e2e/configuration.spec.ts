// The configuration file at phone width (docs/design/first-boot.md: The configuration file):
// Download configuration in the Router's sheet, which takes the admin password; restoring it at first
// boot after a factory reset, in the danger zone, and from the recovery; and the confirm window a
// restore goes through. A restore makes the core exit with 4, and the testbed starts it again, as its
// unit does on the box. The browser trusts every certificate the core has had, as an owner's browser
// that accepted each once, so a restore that brings the saved certificate back shows no warning.
import fs from 'node:fs'
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

type Device = { spec: { name: string; group: string } }

async function screenshot(page: Page, name: string) {
  await page.screenshot({ path: test.info().outputPath(`${name}.png`) })
}

/** A signed-in phone on the Network tab, with the Router's sheet open. */
async function routerSheet(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /Router/ }).click()
  await expect(page.getByRole('dialog', { name: 'Router' })).toBeVisible()
  return page
}

/** The device `id` as the API gives it, once the core answers again. */
async function device(testbed: Testbed, id: string): Promise<Device> {
  let found: Device | undefined
  await expect.poll(async () => {
    const { status, body } = await testbed.get(`/api/v1/devices/${id}`).catch(() => ({ status: 0, body: null }))
    found = status === 200 ? (body as Device) : undefined
    return status
  }, { timeout: 20_000 }).toBe(200)
  return found!
}

/** Whether a confirm window is open, once the core answers. */
async function pending(testbed: Testbed): Promise<number> {
  return (await testbed.get('/api/v1/changesets/pending').catch(() => ({ status: 0 }))).status
}

test('download, factory reset, and restore at first boot bring the router back as it was, with its certificate', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const certificate = testbed.certificate()
  const page = await routerSheet(testbed)
  const sheet = page.getByRole('dialog', { name: 'Router' })

  await sheet.getByRole('button', { name: 'Download configuration' }).click()
  const save = sheet.getByRole('button', { name: /^Download/ })
  await expect(save).toHaveText('Download · needs the password')
  await sheet.getByLabel('Admin password').fill('not-the-password')
  await save.click()
  await expect(sheet.getByLabel('Admin password'), 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  await sheet.getByLabel('Admin password').fill(PASSWORD)
  await screenshot(page, 'download')
  const downloading = page.waitForEvent('download')
  await save.click()
  const download = await downloading
  expect(download.suggestedFilename()).toMatch(/^wrenway-configuration-\d{4}-\d{2}-\d{2}\.age$/)
  const file = test.info().outputPath('configuration.age')
  await download.saveAs(file)
  await expect(sheet.getByRole('button', { name: 'Download configuration' }), 'the sheet is as it was').toBeVisible()

  expect((await testbed.request('POST', '/api/v1/system/factory-reset', { password: PASSWORD })).status).toBe(202)
  await testbed.simulatorStopped()
  await testbed.coreStopped()
  // The box is turned on again: first boot, with a new certificate.
  await testbed.start()
  testbed.signOut()
  expect(testbed.certificate()).not.toEqual(certificate)

  const fresh = await testbed.phone()
  await fresh.goto('/')
  await expect(fresh.getByRole('heading', { name: 'Welcome to Wrenway', level: 1 })).toBeVisible()
  await screenshot(fresh, 'welcome')
  await fresh.getByRole('button', { name: 'Restore a saved configuration' }).click()
  const restore = fresh.getByRole('button', { name: /^Restore/ })
  await expect(restore).toHaveText('Restore · needs the file')
  await fresh.getByLabel('Configuration file').setInputFiles(file)
  await expect(restore).toHaveText('Restore · needs the password')
  await fresh.getByLabel("The file's password").fill(PASSWORD)
  await screenshot(fresh, 'welcome-restore')
  await restore.click()

  // The core starts again on the file, and the page signs in and reloads onto the restored router.
  await expect(fresh.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 20_000 })
  expect(testbed.certificate(), 'the certificate is the saved one').toEqual(certificate)
  await testbed.signIn()
  expect((await device(testbed, tablet)).spec).toMatchObject({ name: 'tablet', group: 'home' })
  // The page confirmed the restore by itself, as it confirms any risky change.
  await expect.poll(() => pending(testbed), { timeout: 10_000 }).toBe(404)
  const revisions = ((await testbed.get('/api/v1/revisions')).body as { items: { status: { summary: string } }[] }).items
  expect(revisions.map((r) => r.status.summary)).toEqual(['Restored a configuration', 'Moved device "tablet" to Home', 'Activated'])
  await screenshot(fresh, 'restored')
})

test('restore in the danger zone takes the admin password, replaces everything, and the page confirms it', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const file = test.info().outputPath('configuration.age')
  fs.writeFileSync(file, await testbed.download())
  await testbed.request('PATCH', `/api/v1/devices/${tablet}`, { spec: { name: 'Kitchen tablet' } })
  const page = await routerSheet(testbed)
  const sheet = page.getByRole('dialog', { name: 'Router' })
  const zone = sheet.getByRole('region', { name: 'Danger zone' })
  await expect(zone).toContainText('Restoring a configuration replaces everything on the router')

  await zone.getByRole('button', { name: 'Restore a configuration' }).click()
  const restore = sheet.getByRole('button', { name: /^Erase and restore/ })
  await expect(restore).toHaveText('Erase and restore · needs the file')
  await zone.getByLabel('Configuration file').setInputFiles(file)
  await zone.getByLabel('Admin password').fill('not-the-password')
  await restore.click()
  await expect(zone.getByLabel('Admin password'), 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  await zone.getByLabel('Admin password').fill(PASSWORD)
  await screenshot(page, 'danger-zone-restore')
  await restore.click()

  // The page reloads onto the restored router, on the tab it was on.
  await expect(page.getByRole('dialog', { name: 'Router' })).toBeHidden({ timeout: 20_000 })
  await expect(page.getByRole('heading', { name: 'Network', level: 1 })).toBeVisible()
  expect((await device(testbed, tablet)).spec.name, 'back as it was in the file').toBe('tablet')
  await expect.poll(() => pending(testbed), { timeout: 10_000 }).toBe(404)
})

test('a restore nobody confirms within 90 seconds goes back to what the router had', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const file = await testbed.download()
  await testbed.request('PATCH', `/api/v1/devices/${tablet}`, { spec: { name: 'Kitchen tablet' } })

  // No page is open: nobody confirms it.
  const { status } = await testbed.upload('/api/v1/system/restore', file, { password: PASSWORD })
  expect(status).toBe(202)
  await expect.poll(() => pending(testbed), { timeout: 20_000 }).toBe(200)
  expect((await device(testbed, tablet)).spec.name, 'restored, pending').toBe('tablet')
  const window = (await testbed.get('/api/v1/changesets/pending')).body as { status: { deadline: string } }
  await testbed.sim('clock', window.status.deadline)

  await expect.poll(async () => (await device(testbed, tablet)).spec.name, { timeout: 20_000 }).toBe('Kitchen tablet')
  expect(await pending(testbed)).toBe(404)
})

test('a file from another box says so before anything changes, and restores once the owner goes on', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const file = test.info().outputPath('configuration.age')
  fs.writeFileSync(file, await testbed.download())
  await testbed.request('PATCH', `/api/v1/devices/${tablet}`, { spec: { name: 'Kitchen tablet' } })
  // The router now runs on another box.
  await testbed.restartSimulator(['--box-id', 'fedcba9876543210fedcba9876543210'])
  const page = await routerSheet(testbed)
  const zone = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Danger zone' })
  await zone.getByRole('button', { name: 'Restore a configuration' }).click()
  await zone.getByLabel('Configuration file').setInputFiles(file)
  await zone.getByLabel('Admin password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Erase and restore' }).click()

  await expect(zone).toContainText('This configuration comes from another box (Simulated box, 4 ports): ports and devices may not match.')
  expect((await device(testbed, tablet)).spec.name, 'nothing changed').toBe('Kitchen tablet')
  await screenshot(page, 'another-box')
  await page.getByRole('button', { name: 'Erase and restore anyway' }).click()

  await expect(page.getByRole('dialog', { name: 'Router' })).toBeHidden({ timeout: 20_000 })
  await expect.poll(async () => (await device(testbed, tablet)).spec.name, { timeout: 20_000 }).toBe('tablet')
})

test('the recovery restores a file with its own password on the device alone with the router', async ({ testbed }) => {
  const laptop = '02:00:00:00:00:02'
  // The box booted just now: the simulated one is an hour old unless told.
  await testbed.startSimulator(['--since-boot', '0s'])
  await testbed.startCore()
  await testbed.activate()
  const id = await testbed.device(laptop, 'laptop')
  const file = test.info().outputPath('configuration.age')
  fs.writeFileSync(file, await testbed.download())
  await testbed.request('PATCH', `/api/v1/devices/${id}`, { spec: { name: 'Old laptop' } })
  await testbed.sim('clock', '--since-boot', '2m')
  const page = await testbed.phone({ device: laptop })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Sign in', level: 1 })).toBeVisible()

  await page.getByRole('button', { name: 'Restore a configuration' }).click()
  await expect(page.getByRole('heading', { name: 'Restore a configuration', level: 1 })).toBeVisible()
  await page.getByLabel('Configuration file').setInputFiles(file)
  await page.getByLabel("The file's password").fill(PASSWORD)
  await screenshot(page, 'recovery-restore')
  await page.getByRole('button', { name: 'Erase and restore' }).click()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 20_000 })
  expect((await device(testbed, id)).spec.name).toBe('laptop')
  await expect.poll(() => pending(testbed), { timeout: 10_000 }).toBe(404)
})
