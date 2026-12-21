// Upgrades from a USB stick at phone width (docs/design/upgrades.md): the Settings tab names the
// version running, offers "Upgrade to 1.2.0" for each upgrade file on a stick that the router takes
// (`wrenway-sim upgrade-stick in`), and says in one line why it refuses any other; Home offers it on
// a card. While an upgrade writes, every signed-in page shows only the upgrade, with its percent and
// Cancel, then "Restarting…", and the box restarts into it on trial: "1.2.0 is on trial", with "Go
// back to 1.1.0", which falls back. A trial that fails falls back too: "1.2.0 didn't pass its trial",
// red on Home until OK. Once a version is kept (`wrenway-sim trial passed`), going back to the
// previous one warns that settings changed since are lost.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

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

/** An activated box running 1.1.0, kept, with a stick holding 1.2.0 plugged in. */
async function boxWithAStick(testbed: Testbed) {
  await testbed.startSimulator(['--firmware', '1.1.0'])
  await testbed.startCore()
  await testbed.activate()
  await testbed.sim('upgrade-stick', 'in', '1.2.0')
}

type Firmware = { version: string; trial: boolean; other: { version: string; state: string } | null }

async function firmware(testbed: Testbed): Promise<Firmware | undefined> {
  const { status, body } = await testbed.request('GET', '/api/v1/system/firmware')
  return status === 200 ? (body as { status: Firmware }).status : undefined
}

/** Upgrades to the stick's 1.2.0 through the API, as the Settings tab does, and waits for its trial. */
async function upgradedOnTrial(testbed: Testbed) {
  expect((await testbed.request('POST', '/api/v1/system/firmware/upgrade', { file: '1' })).status).toBe(202)
  await expect.poll(async () => (await firmware(testbed))?.trial, { timeout: 10_000 }).toBe(true)
}

/** The page, loaded afresh onto Home once the router has restarted, back on the Settings tab. */
async function backOnSettings(page: Page) {
  await expect(page.getByRole('heading', { name: 'Home', level: 1 }), 'loaded afresh once the router is back').toBeVisible({ timeout: 20_000 })
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Settings' }).click()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
}

test('an upgrade on a stick is offered, writes with its percent, and the box restarts into it on trial; going back then falls back', async ({ testbed }) => {
  // Two restarts of the router, each waited for up to 20 seconds.
  test.setTimeout(60_000)
  await testbed.startSimulator(['--firmware', '1.1.0'])
  await testbed.startCore()
  await testbed.activate()
  const page = await settingsTab(testbed)
  const other = await testbed.phone({ signedIn: true })
  await other.goto('/#home')
  await expect(page.getByText('Wrenway 1.1.0')).toBeVisible()
  await expect(page.getByRole('button', { name: /^Upgrade to/ })).toHaveCount(0)

  // The stick goes in while the tab is shown: the tab asks again by itself, and Home offers it too.
  await testbed.sim('upgrade-stick', 'in', '1.2.0')
  await expect(other.getByRole('button', { name: /Upgrade to 1\.2\.0/ })).toBeVisible()
  await page.getByRole('button', { name: 'Upgrade to 1.2.0' }).click()
  const sheet = page.getByRole('dialog', { name: 'Upgrade to 1.2.0' })
  await expect(sheet).toContainText('The router restarts.')
  await screenshot(page, 'upgrade-sheet')
  await sheet.getByRole('button', { name: 'Upgrade', exact: true }).click()

  await expect(sheet, 'the sheet closes').toHaveCount(0)
  await expect(page.getByRole('heading', { name: 'Upgrading to 1.2.0', level: 1 }), 'the upgrade takes the screen').toBeVisible()
  await expect(page.getByRole('progressbar', { name: 'Written' })).toBeVisible()
  await expect(page.getByRole('navigation', { name: 'Tabs' }), 'nothing else is changed meanwhile').toHaveCount(0)
  await expect(other.getByRole('heading', { name: 'Upgrading to 1.2.0', level: 1 }), 'on every signed-in page').toBeVisible()
  await screenshot(page, 'upgrade-writing')
  await expect(page.getByRole('heading', { name: 'Restarting…', level: 1 })).toBeVisible()
  await screenshot(page, 'upgrade-restarting')
  await backOnSettings(page)
  await expect(page.getByText('Wrenway 1.2.0')).toBeVisible()
  await expect(page.getByText('1.2.0 is on trial')).toBeVisible()
  await expect(page.getByRole('button', { name: /^Upgrade to/ }), 'nothing to upgrade while on trial').toHaveCount(0)
  await screenshot(page, 'upgrade-trial')

  await page.getByRole('button', { name: 'Go back to 1.1.0' }).click()
  const back = page.getByRole('dialog', { name: 'Go back to 1.1.0' })
  await expect(back).toContainText('The router restarts.')
  await back.getByRole('button', { name: 'Go back', exact: true }).click()
  await expect(back.getByRole('button', { name: 'Restarting…' })).toBeDisabled()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 20_000 })
  await expect(page.getByRole('alert').filter({ hasText: "1.2.0 didn't pass its trial" }), 'red on Home').toContainText('The router went back to 1.1.0.')
  await backOnSettings(page)
  await expect(page.getByText('Wrenway 1.1.0')).toBeVisible()
  await expect(page.getByText("1.2.0 didn't pass its trial")).toBeVisible()
  const revisions = ((await testbed.get('/api/v1/revisions')).body as { items: unknown[] }).items
  expect(revisions, 'neither is a revision: History has only Activate').toHaveLength(1)
})

test('Cancel stops the upgrade being written, and the router runs on as it was', async ({ testbed }) => {
  await boxWithAStick(testbed)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#home')
  await page.getByRole('button', { name: /Upgrade to 1\.2\.0/ }).click()
  await page.getByRole('dialog', { name: 'Upgrade to 1.2.0' }).getByRole('button', { name: 'Upgrade', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Upgrading to 1.2.0', level: 1 })).toBeVisible()

  await page.getByRole('button', { name: 'Cancel', exact: true }).click()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 }), 'back as it was').toBeVisible()
  await expect(page.getByRole('button', { name: /Upgrade to 1\.2\.0/ }), 'offered again').toBeVisible()
  const jobs = ((await testbed.get('/api/v1/jobs')).body as { items: { status: { kind: string; state: string } }[] }).items
  expect(jobs.filter((j) => j.status.kind === 'upgrade').map((j) => j.status.state)).toEqual(['cancelled'])
  expect((await firmware(testbed))?.version).toBe('1.1.0')
})

test('a file the router refuses says why in one line, and is never offered', async ({ testbed }) => {
  await testbed.startSimulator(['--firmware', '1.1.0'])
  await testbed.startCore()
  await testbed.activate()
  await testbed.sim('upgrade-stick', 'in', '1.2.0', '--name', 'wrenway-1.2.0-x86-64.wwupdate', '--refused', 'another-platform')
  await testbed.sim('upgrade-stick', 'in', '1.0.0')
  await testbed.sim('upgrade-stick', 'in', '1.3.0', '--refused', 'not-signed')
  const page = await settingsTab(testbed)

  await expect(page.getByText('wrenway-1.2.0-x86-64.wwupdate is for another router')).toBeVisible()
  await expect(page.getByText('wrenway-1.0.0-sim.wwupdate is older than this version')).toBeVisible()
  await expect(page.getByText("wrenway-1.3.0-sim.wwupdate isn't signed")).toBeVisible()
  await expect(page.getByRole('button', { name: /^Upgrade to/ })).toHaveCount(0)
  await screenshot(page, 'upgrade-refused')

  // The sticks are pulled: the lines go.
  await testbed.sim('upgrade-stick', 'out')
  await expect(page.getByText(/wwupdate/)).toHaveCount(0)
})

test('a trial that fails falls back, and says so', async ({ testbed }) => {
  await boxWithAStick(testbed)
  await upgradedOnTrial(testbed)

  await testbed.sim('trial', 'failed')
  await expect.poll(async () => (await firmware(testbed))?.version).toBe('1.1.0')
  const page = await settingsTab(testbed)

  await expect(page.getByText('Wrenway 1.1.0')).toBeVisible()
  await expect(page.getByText("1.2.0 didn't pass its trial")).toBeVisible()
  await expect(page.getByRole('button', { name: /^Go back/ }), 'nothing to go back to').toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Upgrade to 1.2.0' }), 'the file may be tried again by hand').toBeVisible()
  await screenshot(page, 'upgrade-fell-back')

  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Home' }).click()
  const failed = page.getByRole('alert').filter({ hasText: "1.2.0 didn't pass its trial" })
  await expect(failed).toBeVisible()
  await screenshot(page, 'upgrade-fell-back-home')
  await failed.getByRole('button', { name: 'OK' }).click()
  await expect(failed).toHaveCount(0)
  await page.reload()
  await expect(page.getByRole('button', { name: /Upgrade to 1\.2\.0/ })).toBeVisible()
  await expect(failed, 'taken away on this browser').toHaveCount(0)
})

test('going back from a kept version warns that settings changed since are lost', async ({ testbed }) => {
  await boxWithAStick(testbed)
  await upgradedOnTrial(testbed)
  await testbed.sim('trial', 'passed')
  const page = await settingsTab(testbed)
  await expect(page.getByText('Wrenway 1.2.0')).toBeVisible()
  await expect(page.getByText(/is on trial/), 'kept').toHaveCount(0)

  await page.getByRole('button', { name: 'Go back to 1.1.0' }).click()
  const sheet = page.getByRole('dialog', { name: 'Go back to 1.1.0' })
  await expect(sheet).toContainText('Settings changed since the upgrade are lost.')
  await screenshot(page, 'go-back-sheet')
  await sheet.getByRole('button', { name: 'Go back', exact: true }).click()

  await backOnSettings(page)
  await expect(page.getByText('Wrenway 1.1.0')).toBeVisible()
  await expect(page.getByText('1.1.0 is on trial')).toBeVisible()
  // Kept, the version gone back from is left: there is nothing to go back to.
  await testbed.sim('trial', 'passed')
  await expect(page.getByRole('button', { name: /^Go back/ })).toHaveCount(0)
  expect((await firmware(testbed))?.other).toEqual({ version: '1.2.0', state: 'left' })
})
