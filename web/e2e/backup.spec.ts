// A configuration file with everything at phone width (#400): what it brings beside the settings, the
// traffic history and what a plugin keeps among it, onto a new install from the stick, and onto a router in
// use, where the core starts again once the page has confirmed it. The example plugin keeps how many times it
// started: one that goes on from the file says "Started 2 times.", one that lost what it kept "Started once.".
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

async function screenshot(page: Page, name: string) {
  await page.waitForTimeout(400)
  await page.screenshot({ path: test.info().outputPath(`${name}.png`), animations: 'disabled' })
}

/** What the API answers at `path`; `undefined` while the core is away. */
const answer = async (testbed: Testbed, path: string) => (await testbed.get(path).catch(() => undefined))?.body

/** What the example says of itself. */
const says = async (testbed: Testbed) => ((await answer(testbed, '/api/v1/plugins/example')) as { status?: { says?: { text: string } } } | undefined)?.status?.says?.text

/** The bytes the home received this year. */
const used = async (testbed: Testbed) => ((await answer(testbed, '/api/v1/usage?period=year')) as { total?: { received_bytes: number } } | undefined)?.total?.received_bytes ?? 0

/** An activated router that counted some traffic, with the example plugin, which started once. */
async function household(testbed: Testbed) {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.request('POST', '/api/v1/plugins/check')
  expect((await testbed.request('POST', '/api/v1/plugins/example/install')).status).toBe(202)
  await expect.poll(() => says(testbed)).toBe('Hello. Started once.')
  await testbed.sim('device-traffic', TABLET, '80000000', '1000000')
  await testbed.request('POST', '/api/v1/traffic/watch', {})
  await expect.poll(() => used(testbed), { timeout: 20_000 }).toBeGreaterThan(1_000_000)
  await testbed.sim('device-traffic', TABLET, '0', '0')
}

/** Downloads everything on the Settings tab: where the file is. */
async function downloads(page: Page): Promise<string> {
  await page.goto('/#settings')
  await page.getByRole('button', { name: 'Download configuration' }).click()
  const sheet = page.getByRole('dialog', { name: 'Download configuration' })
  await expect(sheet.getByRole('button', { name: 'Everything' }), 'unless the owner wants less').toHaveAttribute('aria-pressed', 'true')
  await expect(sheet.getByText('A router restored from it signs in as this one.')).toBeVisible()
  await sheet.getByLabel('Admin password').fill(PASSWORD)
  await screenshot(page, 'download-everything')
  const downloading = page.waitForEvent('download')
  await sheet.getByRole('button', { name: /^Download/ }).click()
  const download = await downloading
  expect(download.suggestedFilename()).toMatch(/^wrenway-everything-\d{4}-\d{2}-\d{2}\.age$/)
  const file = test.info().outputPath('everything.age')
  await download.saveAs(file)
  await expect(sheet).toHaveCount(0)
  return file
}

test('a reinstall that brings a file with everything goes on with its traffic history, and its plugin as the one it was', async ({ testbed }) => {
  await household(testbed)
  const file = await downloads(await testbed.phone({ signedIn: true }))
  const before = await used(testbed)
  // Another box in its place, running from the stick.
  expect((await testbed.request('POST', '/api/v1/system/factory-reset', { password: PASSWORD })).status).toBe(202)
  await testbed.simulatorStopped()
  await testbed.coreStopped()
  testbed.signOut()
  await testbed.startSimulator(['--live'])
  await testbed.sim('disk', 'Example NVMe', '500GB')
  await testbed.startCore()

  const page = await testbed.phone({ onlyThisCertificate: true })
  await page.goto('/')
  await page.getByRole('button', { name: 'Install on this box' }).click()
  await page.getByRole('button', { name: 'Bring a saved configuration' }).click()
  await page.getByLabel('Configuration file').setInputFiles(file)
  await expect(page.getByRole('group', { name: 'What to restore' }).getByRole('button', { pressed: true })).toHaveText('Everything')
  await page.getByLabel("The file's password").fill(PASSWORD)
  await screenshot(page, 'install-bringing-everything')
  await page.getByRole('button', { name: /^Erase and install/ }).click()
  await expect(page.getByRole('heading', { name: 'Remove the USB stick to finish', level: 1 })).toBeVisible()
  await testbed.sim('stick', 'out')

  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 30_000 })
  await testbed.signIn()
  expect(await used(testbed)).toBeGreaterThanOrEqual(before)
  await testbed.sim('upstream', '1', '--internet')
  await expect.poll(() => says(testbed), { timeout: 20_000 }).toBe('Hello. Started 2 times.')
})

test('on a router in use, everything takes the place of what it has once the page confirmed it, and the settings alone leave the rest', async ({ testbed }) => {
  await household(testbed)
  const page = await testbed.phone({ signedIn: true })
  const file = await downloads(page)
  // The plugin is installed anew since, as another one.
  expect((await testbed.request('DELETE', '/api/v1/plugins/example')).status).toBe(204)
  await expect.poll(async () => JSON.stringify(await answer(testbed, '/api/v1/plugins/example'))).toContain('on_offer')
  await testbed.request('POST', '/api/v1/plugins/example/install')
  await expect.poll(() => says(testbed)).toBe('Hello. Started once.')

  const restores = async (how: 'Everything' | 'Settings') => {
    await page.goto('/#settings')
    await page.getByRole('button', { name: 'Restore a configuration' }).click()
    const sheet = page.getByRole('dialog', { name: 'Restore a configuration' })
    await expect(sheet.getByRole('group', { name: 'What to restore' }), 'once there is a file').toHaveCount(0)
    await sheet.getByLabel('Configuration file').setInputFiles(file)
    await sheet.getByRole('button', { name: how }).click()
    await sheet.getByLabel('Admin password').fill(PASSWORD)
    await screenshot(page, `restore-${how.toLowerCase()}`)
    await sheet.getByRole('button', { name: /^Restore/ }).click()
    await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 20_000 })
    await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending').catch(() => undefined))?.status, { timeout: 20_000 }).toBe(404)
  }
  await restores('Settings')
  await page.waitForTimeout(1500)
  expect(await says(testbed), 'the same one').toBe('Hello. Started once.')

  await restores('Everything')
  await expect.poll(() => says(testbed), { timeout: 20_000 }).toBe('Hello. Started 2 times.')
  await page.goto('/#home')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 }), 'the page goes on, signed in').toBeVisible()
})
