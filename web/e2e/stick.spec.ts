// The stick's first page at phone width (docs/design/first-boot.md: The stick's first page): a box
// running live from its USB stick (`wrenway-sim run --live`), at first boot, welcomes with "You're
// running Wrenway from a USB stick." and offers, in this order, Install on this box, naming the disk
// (with an optional saved configuration), Try it first, and Run from live USB with a saved
// configuration. An install goes through the danger zone, to "Remove the USB stick to finish"; once
// the stick is out (`wrenway-sim stick out`) the box restarts from its disk: the simulator's core
// starts again on what the install carried, as the installed box's does.
import fs from 'node:fs'
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

type Device = { spec: { name: string; group: string } }

async function screenshot(page: Page, name: string) {
  await page.screenshot({ path: test.info().outputPath(`${name}.png`) })
}

/** The buttons of the first page: only its action bar's, since it has no Back. */
const choices = (page: Page) => page.getByRole('button')

/** A fresh box running live from its stick, with `disks` put in it. */
async function liveBox(testbed: Testbed, disks: [string, string][]) {
  await testbed.startSimulator(['--live'])
  for (const [model, size] of disks) await testbed.sim('disk', model, size)
  await testbed.startCore()
}

/** A phone on the stick's first page, which no browser has signed in to, trusting the live box's certificate alone. */
async function firstPage(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ onlyThisCertificate: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway', level: 1 })).toBeVisible()
  await expect(page.getByText("You're running Wrenway from a USB stick.")).toBeVisible()
  return page
}

/**
 * The configuration file of an activated router with the tablet in Home, saved as a file; then the
 * box is erased, and starts again live from its stick with `disks`, as a fresh box does, with a new
 * certificate. Gives the file, and that new certificate, which a restore or an install keeps.
 */
async function savedThenFresh(testbed: Testbed, disks: [string, string][]): Promise<{ file: string; certificate: string }> {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const saved = testbed.certificate()
  const file = test.info().outputPath('configuration.age')
  fs.writeFileSync(file, await testbed.download())
  expect((await testbed.request('POST', '/api/v1/system/factory-reset', { password: PASSWORD })).status).toBe(202)
  await testbed.simulatorStopped()
  await testbed.coreStopped()
  testbed.signOut()
  await liveBox(testbed, disks)
  expect(testbed.certificate()).not.toEqual(saved)
  return { file, certificate: testbed.certificate() }
}

/** The device `id` as the API gives it, once the core answers. */
async function device(testbed: Testbed, id: string): Promise<Device> {
  let found: Device | undefined
  await expect.poll(async () => {
    const { status, body } = await testbed.get(`/api/v1/devices/${id}`).catch(() => ({ status: 0, body: null }))
    found = status === 200 ? (body as Device) : undefined
    return status
  }, { timeout: 20_000 }).toBe(200)
  return found!
}

async function shown(testbed: Testbed): Promise<{ live: boolean; installed_on: string | null }> {
  return JSON.parse(await testbed.sim('show'))
}

test('the stick names the disk, installs on it, and the box from its disk goes on at the check', async ({ testbed }) => {
  await liveBox(testbed, [['Example NVMe', '500GB']])
  const page = await firstPage(testbed)
  await expect(page.getByText('Erases Example NVMe 500 GB and installs Wrenway on it.')).toBeVisible()
  await expect(page.getByText('Runs from the stick without changing anything on this box. You can install it later, with what you set up.')).toBeVisible()
  await expect(page.getByText('Runs from the stick with a configuration you saved earlier, until you power off.')).toBeVisible()
  await expect(page.locator('dt'), 'the lines name the three choices in order').toHaveText(['Install on this box', 'Try it first', 'Run from live USB with a saved configuration'])
  await expect(choices(page), 'the bar holds them in the same order').toHaveText(['Install on this box', 'Try it first', 'Run from live USB with a saved configuration'])
  await expect(page.getByRole('button', { name: 'Back' }), 'the first page').toHaveCount(0)
  await screenshot(page, 'stick-first-page')

  await page.getByRole('button', { name: 'Install on this box' }).click()
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await expect(zone.getByText('Erases Example NVMe 500 GB and installs Wrenway on it.', { exact: true })).toHaveAttribute('title', /\/dev\/nvme0n1 · pci-0000:01:00.0-nvme-1 · serial SIM0001/)
  await expect(zone.getByLabel('Admin password'), 'there is none yet').toHaveCount(0)
  const erase = page.getByRole('button', { name: 'Erase and install' })
  await expect(erase).toBeEnabled()
  await screenshot(page, 'stick-install')
  await erase.click()

  await expect(page.getByRole('heading', { name: 'Remove the USB stick to finish', level: 1 })).toBeVisible()
  await expect(page.getByText('Wrenway is installed on Example NVMe 500 GB, with your setup.')).toBeVisible()
  await testbed.sim('stick', 'out')

  // Back from its disk, the wizard goes on past the welcome, which offered the install.
  await expect(page.getByRole('heading', { name: 'Checking your router', level: 1 })).toBeVisible({ timeout: 20_000 })
  expect(await shown(testbed)).toMatchObject({ live: false, installed_on: 'nvme0n1' })
  await screenshot(page, 'stick-installed-check')
})

test("an install that brings a saved configuration comes back from the disk as the saved router, signed in, with the live box's certificate", async ({ testbed }) => {
  const { file, certificate } = await savedThenFresh(testbed, [['Example NVMe', '500GB']])
  const page = await firstPage(testbed)

  await page.getByRole('button', { name: 'Install on this box' }).click()
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await zone.getByRole('button', { name: 'Bring a saved configuration' }).click()
  const erase = page.getByRole('button', { name: /^Erase and install/ })
  await expect(erase).toHaveText('Erase and install · needs the file')
  await zone.getByLabel('Configuration file').setInputFiles(file)
  await expect(erase).toHaveText('Erase and install · needs the password')
  await zone.getByLabel("The file's password").fill('not-the-password')
  await erase.click()
  await expect(zone.getByLabel("The file's password"), 'a wrong password outlines the field red').toHaveAttribute('aria-invalid', 'true')
  expect((await shown(testbed)).live, 'nothing happened').toBe(true)
  await zone.getByLabel("The file's password").fill(PASSWORD)
  await screenshot(page, 'stick-install-brought')
  await erase.click()

  await expect(page.getByRole('heading', { name: 'Remove the USB stick to finish', level: 1 })).toBeVisible()
  await expect(page.getByText('Wrenway is installed on Example NVMe 500 GB, with your saved configuration.')).toBeVisible()
  await screenshot(page, 'stick-install-brought-remove-stick')
  testbed.holdCore()
  await testbed.sim('stick', 'out')
  await expect(page.getByRole('heading', { name: 'Restarting…', level: 1 })).toBeVisible()
  testbed.releaseCore()

  // The page signs in with the file's password and reloads onto the saved router, from its disk.
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 30_000 })
  expect(testbed.certificate(), "the certificate is the box's own, not the saved one").toEqual(certificate)
  expect(await shown(testbed)).toMatchObject({ live: false, installed_on: 'nvme0n1' })
  await testbed.signIn()
  const devices = (await testbed.get('/api/v1/devices')).body as { items: Device[] }
  expect(devices.items.map((d) => d.spec)).toEqual([expect.objectContaining({ name: 'tablet', group: 'home' })])
  expect((await testbed.get('/api/v1/changesets/pending')).status, 'nothing to confirm: no restore').toBe(404)
  await screenshot(page, 'stick-installed-brought')
})

test('two alike disks are a choice by slot, and Try it first goes on live to the check, whose Back returns to the first page', async ({ testbed }) => {
  await liveBox(testbed, [['Example SATA', '1TB'], ['Example SATA', '1TB']])
  const page = await firstPage(testbed)
  await expect(page.getByText('Erases the disk you choose and installs Wrenway on it.')).toBeVisible()

  await page.getByRole('button', { name: 'Install on this box' }).click()
  const zone = page.getByRole('region', { name: 'Danger zone' })
  await expect(zone.getByRole('radio')).toHaveCount(2)
  await expect(page.getByRole('button', { name: /^Erase and install/ })).toHaveText('Erase and install · choose a disk')
  await zone.getByRole('radio', { name: 'Example SATA 1 TB, second slot' }).check()
  await expect(page.getByRole('button', { name: /^Erase and install/ })).toBeEnabled()
  await screenshot(page, 'stick-two-disks')
  await page.getByRole('button', { name: 'Cancel' }).click()

  await page.getByRole('button', { name: 'Try it first' }).click()
  await expect(page.getByRole('heading', { name: 'Checking your router', level: 1 })).toBeVisible()
  await page.getByRole('button', { name: 'Back' }).click()
  await expect(page.getByText("You're running Wrenway from a USB stick.")).toBeVisible()
  await expect(page.getByRole('button', { name: 'Install on this box' }), 'installing is still offered').toBeVisible()
  expect((await shown(testbed)).live).toBe(true)
})

test('with no disk to take it, Try it first from a saved configuration runs the saved router from the stick', async ({ testbed }) => {
  const { file, certificate } = await savedThenFresh(testbed, [])
  const page = await firstPage(testbed)
  await expect(page.getByText("You're running Wrenway from a USB stick.")).toBeVisible()
  await expect(page.getByText('Install on this box'), 'not offered at all').toHaveCount(0)
  await expect(page.getByText('Try it first', { exact: true }).first()).toBeVisible()
  await expect(choices(page), 'Try it first comes first').toHaveText(['Try it first', 'Run from live USB with a saved configuration'])
  await screenshot(page, 'stick-no-disk')

  await page.getByRole('button', { name: 'Run from live USB with a saved configuration' }).click()
  await expect(page.getByText('For this session only')).toBeVisible()
  const restore = page.getByRole('button', { name: /^Restore/ })
  await expect(restore).toHaveText('Restore · needs the file')
  await page.getByLabel('Configuration file').setInputFiles(file)
  await page.getByLabel("The file's password").fill(PASSWORD)
  await screenshot(page, 'stick-try-restore')
  await restore.click()

  // The core starts again on the file, and the page signs in and reloads onto the restored router, live.
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible({ timeout: 20_000 })
  expect(testbed.certificate(), "the certificate is the box's own, not the saved one").toEqual(certificate)
  expect((await shown(testbed)).live, 'still from the stick').toBe(true)
  await testbed.signIn()
  const devices = (await testbed.get('/api/v1/devices')).body as { items: { id: string }[] }
  expect((await device(testbed, devices.items[0].id)).spec).toMatchObject({ name: 'tablet', group: 'home' })
})

test('the stick upgrades only the existing installation and asks for removal', async ({ testbed }) => {
  await testbed.startSimulator(['--live'])
  await testbed.sim('disk', 'Blank', '1TB')
  await testbed.sim('disk', 'Existing', '500GB', '--installed')
  await testbed.startCore()
  const page = await firstPage(testbed)
  await page.getByRole('button', { name: 'Upgrade existing installation' }).click()
  await expect(page.getByText('Upgrade Wrenway on Existing 500 GB.')).toBeVisible()
  await expect(page.getByText(/Blank|Erase and install|Bring a saved configuration/)).toHaveCount(0)
  await page.getByRole('button', { name: 'Upgrade Wrenway' }).click()
  await expect(page.getByRole('heading', { name: 'Remove the USB stick to finish' })).toBeVisible()
  await expect(page.getByText('Pull the USB stick out of the router. Once it has restarted, open the router at its usual address.')).toBeVisible()
  await testbed.sim('stick', 'out')
  expect(await shown(testbed)).toMatchObject({ live: false, installed_on: 'nvme1n1' })
})
