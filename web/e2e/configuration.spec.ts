// The configuration file at phone width (docs/design/first-boot.md: The configuration file):
// Download configuration on the Settings tab, which takes the admin password; restoring it at first
// boot after a factory reset, in the danger zone, and from the recovery; and the confirm window a
// restore goes through. On a router with History a restore is a revision, and the core goes on; on one
// without (first boot), the core exits with 4, and the testbed starts it again, as its unit does on the
// box. A restore keeps the router's own certificate: the file holds none. So a browser that met the
// router only at first boot, after a factory reset, reaches it again once the restore is in place.
import fs from 'node:fs'
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

type Device = { spec: { name: string; group: string } }

async function screenshot(page: Page, name: string) {
  await page.screenshot({ path: test.info().outputPath(`${name}.png`) })
}

/** A signed-in phone on the Settings tab. */
async function settingsTab(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#settings')
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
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

/** History's summaries, newest first. */
async function summaries(testbed: Testbed): Promise<string[]> {
  const revisions = (await testbed.get('/api/v1/revisions')).body as { items: { status: { summary: string } }[] }
  return revisions.items.map((r) => r.status.summary)
}

/** Whether a confirm window is open, once the core answers. */
async function pending(testbed: Testbed): Promise<number> {
  return (await testbed.get('/api/v1/changesets/pending').catch(() => ({ status: 0 }))).status
}

test('download, factory reset, and restore at first boot bring the router back as it was, keeping the first-boot certificate', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const certificate = testbed.certificate()
  const page = await settingsTab(testbed)

  await page.getByRole('button', { name: 'Download configuration' }).click()
  const sheet = page.getByRole('dialog', { name: 'Download configuration' })
  const save = sheet.getByRole('button', { name: /^Download/ })
  await expect(save).toHaveText('Download · needs the password')
  await sheet.getByLabel('Admin password').fill('not-the-password')
  await save.click()
  await expect(sheet.getByLabel('Admin password'), 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  await expect(page.getByRole('alert'), 'and says so over the screen').toHaveText('Incorrect admin password.')
  await expect(sheet, 'the sheet stays open').toBeVisible()
  await sheet.getByLabel('Admin password').fill(PASSWORD)
  await screenshot(page, 'download')
  const downloading = page.waitForEvent('download')
  await save.click()
  const download = await downloading
  expect(download.suggestedFilename()).toMatch(/^wrenway-configuration-\d{4}-\d{2}-\d{2}\.age$/)
  const file = test.info().outputPath('configuration.age')
  await download.saveAs(file)
  await expect(sheet, 'the sheet closes once the file is saved').toHaveCount(0)

  expect((await testbed.request('POST', '/api/v1/system/factory-reset', { password: PASSWORD })).status).toBe(202)
  await testbed.simulatorStopped()
  await testbed.coreStopped()
  // The box is turned on again: first boot, with a new certificate, which the owner's browser accepts.
  await testbed.start()
  testbed.signOut()
  expect(testbed.certificate()).not.toEqual(certificate)

  const firstBoot = testbed.certificate()
  const fresh = await testbed.phone({ onlyThisCertificate: true })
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
  expect(testbed.certificate(), 'the certificate is the first boot one, not the saved one').toEqual(firstBoot)
  await testbed.signIn()
  expect((await device(testbed, tablet)).spec).toMatchObject({ name: 'tablet', group: 'home' })
  // The page confirmed the restore by itself, as it confirms any risky change.
  await expect.poll(() => pending(testbed), { timeout: 10_000 }).toBe(404)
  const revisions = ((await testbed.get('/api/v1/revisions')).body as { items: { status: { summary: string } }[] }).items
  expect(revisions.map((r) => r.status.summary)).toEqual(['Restored a configuration', 'Moved device "tablet" to Home', 'Activated'])
  await screenshot(fresh, 'restored')
})

test('restore in the danger zone takes the admin password, adds a revision, and the page confirms it', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const file = test.info().outputPath('configuration.age')
  fs.writeFileSync(file, await testbed.download())
  await testbed.request('PATCH', `/api/v1/devices/${tablet}`, { spec: { name: 'Kitchen tablet' } })
  const history = await summaries(testbed)
  const certificate = testbed.certificate()
  const page = await settingsTab(testbed)
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await expect(zone).toContainText("Restoring a configuration replaces the router's configuration with what the file holds, as a new entry in History. It reverts unless a page reaches the router afterwards.")

  await zone.getByRole('button', { name: 'Restore a configuration' }).click()
  const sheet = page.getByRole('dialog', { name: 'Restore a configuration' })
  const restore = sheet.getByRole('button', { name: /^Restore/ })
  await expect(restore).toHaveText('Restore · needs the file')
  await sheet.getByLabel('Configuration file').setInputFiles(file)
  await sheet.getByLabel('Admin password').fill('not-the-password')
  await restore.click()
  await expect(sheet.getByLabel('Admin password'), 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  await expect(page.getByRole('alert'), 'and says so over the screen').toHaveText('Incorrect admin password.')
  await expect(sheet, 'the sheet stays open').toBeVisible()
  await screenshot(page, 'restore-sheet-wrong-password')
  await sheet.getByLabel('Admin password').fill(PASSWORD)
  await screenshot(page, 'restore-sheet')
  await restore.click()

  // The page signs in again, loads the Home tab afresh, and confirms the restore.
  await expect(page.getByRole('heading', { name: 'Home', level: 1 }), 'loaded afresh onto the Home tab').toBeVisible({ timeout: 20_000 })
  await expect(page).toHaveURL(/#home$/)
  expect((await device(testbed, tablet)).spec.name, 'back as it was in the file').toBe('tablet')
  await expect.poll(() => pending(testbed), { timeout: 10_000 }).toBe(404)
  expect(await summaries(testbed), 'one revision more: History is kept').toEqual(['Restored a configuration', ...history])
  expect(testbed.certificate(), 'the certificate is kept').toEqual(certificate)
})

test('a restore nobody confirms within 90 seconds goes back to what the router had', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const file = await testbed.download()
  await testbed.request('PATCH', `/api/v1/devices/${tablet}`, { spec: { name: 'Kitchen tablet' } })

  // No page is open: nobody confirms it.
  const { status, body } = await testbed.upload('/api/v1/system/restore', file, { password: PASSWORD })
  expect(status, 'a revision, pending').toBe(201)
  expect((await device(testbed, tablet)).spec.name, 'restored, pending').toBe('tablet')
  const window = body as { status: { deadline: string } }
  await testbed.sim('clock', window.status.deadline)

  await expect.poll(async () => (await device(testbed, tablet)).spec.name, { timeout: 20_000 }).toBe('Kitchen tablet')
  expect(await pending(testbed)).toBe(404)
})

test('a restore at first boot that nobody confirms goes back to first boot, and its page says so until OK', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const file = await testbed.download()
  expect((await testbed.request('POST', '/api/v1/system/factory-reset', { password: PASSWORD })).status).toBe(202)
  await testbed.simulatorStopped()
  await testbed.coreStopped()
  await testbed.start()
  testbed.signOut()

  expect((await testbed.upload('/api/v1/system/restore', file, { password: PASSWORD })).status).toBe(202)
  // The core starts again on the file, pending in the confirm window; no page confirms it.
  let deadline = ''
  await expect.poll(async () => {
    try {
      await testbed.signIn()
      const { status, body } = await testbed.get('/api/v1/changesets/pending')
      if (status === 200) deadline = (body as { status: { deadline: string } }).status.deadline
      return status
    } catch {
      return 0
    }
  }, { timeout: 20_000 }).toBe(200)
  await testbed.sim('clock', deadline)

  // The core starts again on what it had: first boot.
  testbed.signOut()
  await expect.poll(async () => (await testbed.get('/api/v1/setup').catch(() => ({ status: 0, body: null }))).body, { timeout: 20_000 })
    .toMatchObject({ status: { activated: false } })
  const page = await testbed.phone()
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway', level: 1 })).toBeVisible()
  const notice = page.getByRole('alert')
  await expect(notice).toHaveText("Reverted: Restored a configuration. It wasn't confirmed within 90 seconds.OK")
  await screenshot(page, 'revert-notice-first-boot')

  await notice.getByRole('button', { name: 'OK' }).tap()
  await expect(notice).toHaveCount(0)
  await page.reload()
  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway', level: 1 })).toBeVisible()
  await page.waitForTimeout(1_000)
  await expect(page.getByRole('alert'), 'dismissed for good').toHaveCount(0)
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
  const page = await settingsTab(testbed)
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await zone.getByRole('button', { name: 'Restore a configuration' }).click()
  const sheet = page.getByRole('dialog', { name: 'Restore a configuration' })
  await sheet.getByLabel('Configuration file').setInputFiles(file)
  await sheet.getByLabel('Admin password').fill(PASSWORD)
  await sheet.getByRole('button', { name: 'Restore', exact: true }).click()

  await expect(sheet).toContainText('This configuration comes from another box (Simulated box, 4 ports): ports and devices may not match.')
  expect((await device(testbed, tablet)).spec.name, 'nothing changed').toBe('Kitchen tablet')
  await screenshot(page, 'another-box')
  await sheet.getByRole('button', { name: 'Restore anyway' }).click()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 }), 'loaded afresh onto the Home tab').toBeVisible({ timeout: 20_000 })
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
  await page.getByLabel("The file's password").fill('not-the-password')
  await page.getByRole('button', { name: 'Restore', exact: true }).click()
  await expect(page.getByLabel("The file's password"), 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  await expect(page.getByRole('alert'), 'and says so over the screen').toHaveText('Incorrect file password.')
  await page.getByLabel("The file's password").fill(PASSWORD)
  await screenshot(page, 'recovery-restore')
  await page.getByRole('button', { name: 'Restore', exact: true }).click()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 20_000 })
  expect((await device(testbed, id)).spec.name).toBe('laptop')
  await expect.poll(() => pending(testbed), { timeout: 10_000 }).toBe(404)
})
