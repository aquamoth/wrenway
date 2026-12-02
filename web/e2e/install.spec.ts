// Install on this box at phone width (docs/design/first-boot.md: Install on this box): while the router
// runs live from the USB stick, the Settings tab offers it in its danger zone. Its sheet says the
// current setup is kept, names the disk, and takes the admin password. The page then follows the
// install to "Remove the USB stick to finish"; once the stick is out (`wrenway-sim stick out`) the box
// restarts from its disk, no longer live: the page says "Restarting…" until it answers, then loads
// afresh onto the daily view's Home tab, with everything as it was.
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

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

/** A live box from its stick, with `disks` put in it, activated. */
async function liveBox(testbed: Testbed, disks: [string, string][]) {
  await testbed.startSimulator(['--live'])
  for (const [model, size] of disks) await testbed.sim('disk', model, size)
  await testbed.startCore()
  await testbed.activate()
}

test('install on this box names the disk, keeps the setup, and the box restarts from its disk once the stick is out, onto Home', async ({ testbed }) => {
  await liveBox(testbed, [['Example NVMe', '500GB']])
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  const page = await settingsTab(testbed)
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await expect(zone).toContainText('Installing on this box erases Example NVMe 500 GB and installs Wrenway on it. Your current setup is kept')

  await screenshot(page, 'settings-live-top')
  await page.evaluate(() => window.scrollTo(0, document.documentElement.scrollHeight))
  await screenshot(page, 'settings-live-bottom')
  await zone.getByRole('button', { name: 'Install on this box' }).click()
  const sheet = page.getByRole('dialog', { name: 'Install on this box' })
  await expect(sheet).toContainText('Your current setup is kept')
  await expect(sheet.getByText('Erases Example NVMe 500 GB and installs Wrenway on it.', { exact: true })).toHaveAttribute('title', /\/dev\/nvme0n1 · pci-0000:01:00.0-nvme-1 · serial SIM0001/)
  const erase = sheet.getByRole('button', { name: /^Erase and install/ })
  await expect(erase).toHaveText('Erase and install · needs the password')
  await expect(erase).toBeDisabled()
  const field = sheet.getByLabel('Admin password')
  await field.fill('not-the-password')
  await erase.click()
  await expect(field, 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  expect(JSON.parse(await testbed.sim('show')).live, 'nothing happened').toBe(true)
  await screenshot(page, 'install-confirm')
  await field.fill(PASSWORD)
  await erase.click()

  await expect(page.getByRole('heading', { name: 'Remove the USB stick to finish', level: 1 })).toBeVisible()
  await expect(page.getByText('Wrenway is installed on Example NVMe 500 GB, with your setup.')).toBeVisible()
  await screenshot(page, 'install-remove-stick')
  // The box takes a while to come back from its disk: the page says it restarts meanwhile.
  await page.evaluate(() => void ((window as { before?: boolean }).before = true))
  testbed.holdCore()
  await testbed.sim('stick', 'out')
  await expect(page.getByRole('heading', { name: 'Restarting…', level: 1 })).toBeVisible()
  await expect(page.getByText('The router is starting from Example NVMe 500 GB. This page goes on by itself once it answers.')).toBeVisible()
  await expect(page.getByText('Pull the USB stick out of the router.', { exact: false }), 'in place of the stick').toHaveCount(0)
  testbed.releaseCore()

  // Back from its disk, the page loads afresh by itself, onto the daily view's Home tab, the router
  // no longer live.
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  expect(new URL(page.url()).hash).toBe('#home')
  expect(await page.evaluate(() => (window as { before?: boolean }).before), 'a new page, not the one before').toBeUndefined()
  const shown = JSON.parse(await testbed.sim('show'))
  expect([shown.live, shown.installed_on, shown.reboots]).toEqual([false, 'nvme0n1', 1])
  const system = (await testbed.get('/api/v1/system')).body as { status: { live: boolean; disks: unknown[] } }
  expect([system.status.live, system.status.disks]).toEqual([false, []])
  const devices = (await testbed.get('/api/v1/devices')).body as { items: { spec: { name: string } }[] }
  expect(devices.items.map((d) => d.spec.name), 'the setup is kept').toEqual(['tablet'])
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Settings' }).click()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Install on this box' }), 'installed, it is offered no more').toHaveCount(0)
})

test('two identical disks are told apart by their slot, and the install needs one chosen', async ({ testbed }) => {
  await liveBox(testbed, [['Example SATA', '1TB'], ['Example SATA', '1TB']])
  const page = await settingsTab(testbed)
  const zone = page.getByRole('region', { name: 'Danger zone' })

  await zone.getByRole('button', { name: 'Install on this box' }).click()
  const sheet = page.getByRole('dialog', { name: 'Install on this box' })
  const erase = sheet.getByRole('button', { name: /^Erase and install/ })
  await expect(erase).toHaveText('Erase and install · choose a disk')
  await expect(sheet.getByRole('radio')).toHaveCount(2)
  await sheet.getByRole('radio', { name: 'Example SATA 1 TB, second slot' }).check()
  await sheet.getByLabel('Admin password').fill(PASSWORD)
  await screenshot(page, 'install-two-disks')
  await erase.click()

  await expect(page.getByRole('heading', { name: 'Remove the USB stick to finish', level: 1 })).toBeVisible()
  testbed.holdCore()
  await testbed.sim('stick', 'out')
  await expect(page.getByRole('heading', { name: 'Restarting…', level: 1 })).toBeVisible()
  await screenshot(page, 'install-restarting')
  testbed.releaseCore()
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).installed_on).toBe('nvme1n1')
})

test('a router not running from the stick offers no install, and neither a restore nor Restart says anything of a session', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await settingsTab(testbed)

  await expect(page.getByRole('button', { name: 'Install on this box' })).toHaveCount(0)
  await expect(page.getByRole('region', { name: 'Danger zone' })).not.toContainText('for this session only')
  await page.getByRole('button', { name: 'Restart', exact: true }).click()
  const restart = page.getByRole('dialog', { name: 'Restart' })
  await expect(restart.getByRole('button', { name: 'Restart now', exact: true })).toBeVisible()
})

test('on the stick, a restore is for this session only, and Restart says the session is lost', async ({ testbed }) => {
  await liveBox(testbed, [])
  const page = await settingsTab(testbed)

  await expect(page.getByRole('button', { name: 'Install on this box' }), 'no disk can take it').toHaveCount(0)
  await expect(page.getByRole('region', { name: 'Danger zone' })).toContainText(
    'as a new entry in History, for this session only. It reverts unless a page reaches the router afterwards.',
  )
  await page.getByRole('button', { name: 'Restart', exact: true }).click()
  const restart = page.getByRole('dialog', { name: 'Restart' })
  await expect(restart.getByRole('button', { name: 'Restart now · the session is lost' })).toBeVisible()
})
