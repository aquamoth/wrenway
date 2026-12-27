// The Settings tab at phone width, last in the tab bar (the router's sheet on the Network tab shows it too):
// one page, the everyday rows first and the danger zone last, each row opening its action's sheet.
// Restart asks once and reboots the box keeping everything; the factory reset in the danger zone says
// what is lost, takes the admin password again, erases everything and powers the box off. On its next
// start the appliance is at first boot, with a new certificate. Under it all, a quiet link opens the
// open-source licences.
import fs from 'node:fs'
import path from 'node:path'
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const LOST = "Can't reach the router · reconnecting…"

/** A signed-in phone on the Settings tab. */
async function settingsTab(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#settings')
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  return page
}

async function screenshot(page: Page, name: string) {
  await page.screenshot({ path: test.info().outputPath(`${name}.png`) })
}

test('one page that scrolls as a whole: the everyday rows first, the danger zone last, and no action bar', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)

  const rows = page.getByRole('main').getByRole('button')
  await expect(rows).toHaveText(['Stable', 'Nightly', 'Canary', /Download configuration/, /Restart/, /Change admin password/, /Plugins/, 'Mbit/s', 'MB/s', /Restore a configuration/, /Factory reset/])
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await expect(zone.getByRole('button')).toHaveText([/Restore a configuration/, /Factory reset/])
  await expect(page.getByRole('main').getByRole('link'), 'the licences, under it all').toHaveText(['Open-source licences'])
  // Nothing in the page is pinned or scrolls on its own: it scrolls as a whole, under the tab bar.
  const apart = await page.getByRole('main').evaluate((main) => [...main.querySelectorAll('*')].filter((e) => {
    const style = getComputedStyle(e)
    return ['fixed', 'sticky'].includes(style.position) || ['auto', 'scroll'].includes(style.overflowY)
  }).length)
  expect(apart).toBe(0)
  await expect(page.locator('button:not(main button, nav button)'), 'no action bar').toHaveCount(0)
  await screenshot(page, 'settings-top')
  await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight))
  await screenshot(page, 'settings-bottom')
})

test('a router too small for plugins has no Plugins row', async ({ testbed }) => {
  await testbed.startSimulator(['--no-plugins'])
  await testbed.startCore()
  await testbed.activate()
  const page = await settingsTab(testbed)

  const rows = page.getByRole('main').getByRole('button')
  await expect(rows).toHaveText(['Stable', 'Nightly', 'Canary', /Download configuration/, /Restart/, /Change admin password/, 'Mbit/s', 'MB/s', /Restore a configuration/, /Factory reset/])
  await screenshot(page, 'settings-no-plugins')
})

test('traffic is in Mbit/s until this device is set to MB/s, which it keeps (#341)', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)

  const unit = page.getByRole('group', { name: 'Traffic in' })
  await expect(unit.getByRole('button', { name: 'Mbit/s' })).toHaveAttribute('aria-pressed', 'true')
  await unit.getByRole('button', { name: 'MB/s' }).click()
  await expect(unit.getByRole('button', { name: 'MB/s' })).toHaveAttribute('aria-pressed', 'true')
  await page.reload()
  await expect(page.getByRole('group', { name: 'Traffic in' }).getByRole('button', { name: 'MB/s' })).toHaveAttribute('aria-pressed', 'true')
})

test('Open-source licences opens the third-party notices in a tab of their own', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)

  const [notices] = await Promise.all([page.waitForEvent('popup'), page.getByRole('link', { name: 'Open-source licences' }).click()])

  await expect(notices).toHaveURL(/\/third-party-notices\.txt$/)
  await expect(notices.locator('body')).toContainText('Third-party software in the Wrenway web UI, and its licences.')
})

test('closing a sheet changes nothing, and opening it again starts afresh', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)

  await page.getByRole('button', { name: 'Download configuration' }).click()
  const sheet = page.getByRole('dialog', { name: 'Download configuration' })
  await sheet.getByLabel('Admin password').fill(PASSWORD)
  await page.keyboard.press('Escape')
  await expect(sheet).toHaveCount(0)
  await page.getByRole('button', { name: 'Download configuration' }).click()
  await expect(sheet.getByLabel('Admin password'), 'what was typed went with the sheet').toHaveValue('')
  await sheet.getByRole('button', { name: 'Cancel' }).click()
  await expect(sheet).toHaveCount(0)
})

/** Whether the page was loaded afresh since `mark(page)`. */
const mark = (page: Page) => page.evaluate(() => Object.assign(window, { notReloaded: true }))
const loadedAfresh = (page: Page) => page.evaluate(() => !('notReloaded' in window))

test('the admin password is changed with the current one: this browser stays signed in, and every other signs in again (#489)', async ({ testbed }) => {
  const NEW = 'harbor-violet-quartz-meadow-208'
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)
  const other = await testbed.phone({ signedIn: true })
  await other.goto('/#family')
  await expect(other.getByRole('heading', { name: 'Family', level: 1 })).toBeVisible()

  await page.getByRole('button', { name: 'Change admin password' }).click()
  const sheet = page.getByRole('dialog', { name: 'Change admin password' })
  const current = sheet.getByLabel('Current password')
  const fresh = sheet.getByLabel('New password')
  const change = sheet.getByRole('button', { name: /^Change password/ })
  // What a password manager goes by.
  await expect(sheet.locator('input[autocomplete="username"]')).toHaveValue('root')
  await expect(current).toHaveAttribute('autocomplete', 'current-password')
  await expect(fresh).toHaveAttribute('autocomplete', 'new-password')

  await expect(change).toHaveText('Change password · needs the current one')
  await current.fill('not-the-password')
  await fresh.fill('too-short')
  await expect(change).toHaveText('Change password · needs 12 characters')
  await expect(change).toBeDisabled()
  await fresh.fill(NEW)
  await change.click()
  await expect(current, 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  await expect(fresh).toHaveAttribute('aria-invalid', 'false')
  await expect(page.getByRole('alert')).toHaveText('Incorrect admin password.')
  await expect(other.getByRole('heading', { name: 'Family', level: 1 }), 'nothing changed').toBeVisible()
  await screenshot(page, 'change-password-wrong')

  await current.fill(PASSWORD)
  await change.click()
  await expect(sheet).toHaveCount(0)

  // The other browser hears it with no tap, and only the new password signs it in.
  await expect(other.getByRole('heading', { name: 'Sign in' })).toBeVisible()
  await other.getByLabel('Admin password').fill(PASSWORD)
  await other.getByRole('button', { name: 'Sign in' }).click()
  await expect(other.getByRole('alert')).toHaveText('Incorrect admin password.')
  await other.getByLabel('Admin password').fill(NEW)
  await other.getByRole('button', { name: 'Sign in' }).click()
  await expect(other.getByRole('heading', { name: 'Family', level: 1 })).toBeVisible()
  await page.reload()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 }), 'still signed in').toBeVisible()
})

test('restart asks once, says Restarting… while the box is down, and loads the Home tab afresh once the router is back', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)

  await page.getByRole('button', { name: 'Restart', exact: true }).click()
  const sheet = page.getByRole('dialog', { name: 'Restart' })
  await expect(sheet.getByRole('button', { name: 'Restart now' })).toBeVisible()
  await screenshot(page, 'restart-sheet')
  await sheet.getByRole('button', { name: 'Cancel' }).click()
  await expect(sheet).toHaveCount(0)
  expect(JSON.parse(await testbed.sim('show')).reboots, 'Cancel restarts nothing').toBe(0)
  await page.getByRole('button', { name: 'Restart', exact: true }).click()
  await mark(page)
  await sheet.getByRole('button', { name: 'Restart now' }).click()

  await expect(sheet.getByRole('button', { name: 'Restarting…' }), 'once the router answered').toBeDisabled()
  await expect(sheet.getByRole('button', { name: 'Cancel' }), 'nothing to cancel').toHaveCount(0)
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reboots).toBe(1)
  // The simulated box's HAL started afresh, and the core handed it everything again.
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability).not.toBeNull()
  // On a box the restart stops the core too, and it starts again with the box; here the test does it.
  await testbed.stopCore()
  await expect(page.getByRole('status')).toHaveText(LOST, { timeout: 5_000 })
  await expect(sheet.getByRole('button', { name: 'Restarting…' }), 'while the box is down').toBeVisible()
  await screenshot(page, 'restarting')
  await testbed.startCore()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 }), 'still signed in, on the Home tab').toBeVisible({ timeout: 15_000 })
  await expect(page).toHaveURL(/#home$/)
  expect(await loadedAfresh(page), 'a real page load').toBe(true)
  const revisions = ((await testbed.get('/api/v1/revisions')).body as { items: unknown[] }).items
  expect(revisions, 'a restart is no revision: History has only Activate').toHaveLength(1)
})

test('a restart the router answers all along, as the simulator does, loads the Home tab afresh too', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)

  await page.getByRole('button', { name: 'Restart', exact: true }).click()
  await mark(page)
  await page.getByRole('dialog', { name: 'Restart' }).getByRole('button', { name: 'Restart now' }).click()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 15_000 })
  await expect(page).toHaveURL(/#home$/)
  expect(await loadedAfresh(page), 'a real page load').toBe(true)
})

test('a factory reset says what is lost, takes the password again, erases everything and powers the box off; it starts at first boot', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  const certificate = testbed.certificate()
  const page = await settingsTab(testbed)
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await expect(zone).toContainText('configuration, accounts, sessions, agent grants, certificate, logs and statistics')
  await expect(zone).toContainText('Only its installed version stays')

  await zone.getByRole('button', { name: 'Factory reset' }).click()
  const sheet = page.getByRole('dialog', { name: 'Factory reset' })
  const erase = sheet.getByRole('button', { name: /^Erase and shut down/ })
  await expect(erase).toHaveText('Erase and shut down · needs the password')
  await expect(erase).toBeDisabled()
  const field = sheet.getByLabel('Admin password')
  await field.fill('not-the-password')
  await erase.click()
  await expect(field, 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  await expect(page.getByRole('alert'), 'and says so over the screen').toHaveText('Incorrect admin password.')
  await expect(sheet, 'the sheet stays open').toBeVisible()
  expect((await testbed.get('/api/v1/setup')).status, 'nothing happened: the core serves on').toBe(200)
  await field.fill(PASSWORD)
  await screenshot(page, 'factory-reset-sheet')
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
