// Two devices that are one machine (#287), at phone width. A laptop's cable and its Wi-Fi are two
// devices under one name until the owner says otherwise: Same machine as… on either's sheet lists the
// other devices, the same name first, asks which name and group the machine keeps, and makes them one,
// drawn once on the map with a line from each place it is on (#256), with no anomaly. Not this machine
// splits the Wi-Fi off again, into Untrusted, and History's Roll back undoes either.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const CABLE = '02:00:00:00:00:01'
const WIFI = '02:00:00:00:00:05'
const TABLET = '02:00:00:00:00:02'
const ATTIC_AP = '02:00:00:00:00:23'
/** Light blue, as a Wi-Fi line is drawn (`WIFI` in src/pages/network/shapes.ts). */
const WIFI_LINE = '#38bdf8'

const map = (page: Page) => page.getByRole('list', { name: 'Network' })
const item = (page: Page, name: string) => map(page).getByRole('listitem').filter({ has: page.getByRole('button', { name, exact: true }) })
const device = (page: Page, name: string) => map(page).getByRole('button', { name: new RegExp(`^${name} `) })
const row = (page: Page, name: RegExp) => page.getByRole('main').getByRole('button', { name })

async function onTab(page: Page, tab: string) {
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: tab }).click()
  await expect(page.getByRole('heading', { name: tab, level: 1 })).toBeVisible()
}

/** The access group the simulator was last told `mac` is in, by its reachability area. */
async function groupOf(testbed: Testbed, mac: string) {
  const { reachability } = JSON.parse(await testbed.sim('show')) as { reachability?: { groups: { id: string; devices: string[] }[] } }
  return reachability?.groups.find((g) => g.devices.includes(mac))?.id
}

/** The id of the device listed with `mac` first. */
async function idOf(testbed: Testbed, mac: string) {
  const items = ((await testbed.get('/api/v1/devices')).body as { items: { id: string; status: { hardware_addresses: string[] } }[] }).items
  return items.find((d) => d.status.hardware_addresses[0] === mac)!.id
}

test('a laptop on a port and on an access point’s Wi-Fi at once, made one machine, is drawn once with both lines, its sheet lists both places, and nothing is an anomaly', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'access-point', '127.0.3.11', ATTIC_AP, '--name', 'attic-ap', '--model', 'Example AP-2', '--port', '3')
  await testbed.activate()
  await testbed.device(CABLE, 'laptop', 'home')
  await testbed.sim('lease', CABLE, '--port', '2')
  await testbed.sim('lease', WIFI, '--hostname', 'laptop', '--on', ATTIC_AP, '--signal', '-60')
  const ap = await testbed.found('attic-ap')
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${ap.id}`, { spec: { trusted: true } })).status).toBe(200)
  await testbed.setUpByHand(ap.id)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${ap.id}/check`)).status).toBe(200)
  const anomalies = async () => ((await testbed.get('/api/v1/anomalies')).body as { items: { id: string }[] }).items.map((a) => a.id)
  const apart = await anomalies()

  const cable = await idOf(testbed, CABLE)
  const merged = await testbed.request('POST', `/api/v1/devices/${cable}/merge`, { with: await idOf(testbed, WIFI) })
  expect(merged.status).toBe(200)

  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await expect(device(page, 'laptop')).toHaveCount(1)
  // A line from the router's port 2, and a Wi-Fi line from the access point, with its signal.
  await expect(item(page, 'laptop Home').getByRole('img', { name: 'Signal −60 dBm' })).toBeVisible()
  await expect(page.locator(`svg line[stroke="${WIFI_LINE}"]`)).toHaveCount(1)
  await expect.poll(async () => (await item(page, 'Router').locator('text').filter({ hasText: /^\d+$/ }).allTextContents()).sort()).toEqual(['1', '2', '3'])

  await device(page, 'laptop').click()
  const sheet = page.getByRole('dialog', { name: 'laptop' })
  await expect(sheet.getByText('Router, port 2 · Strong')).toBeVisible()
  await expect(sheet.getByText('attic-ap, Wi-Fi · Weak')).toBeVisible()
  await expect(sheet.getByRole('region', { name: 'Hardware addresses' })).toContainText(CABLE)
  await expect(sheet.getByRole('region', { name: 'Hardware addresses' })).toContainText(WIFI)
  expect(await anomalies()).toEqual(apart)
  const { body } = await testbed.get('/api/v1/links')
  expect((body as { items: { source: string }[] }).items.map((l) => l.source)).not.toContain('several_addresses')
  expect(await groupOf(testbed, WIFI)).toBe('home')
})

test('Same machine as… on the Wi-Fi’s sheet lists the laptop first, says what the machine keeps, and makes one; Not this machine splits the Wi-Fi off into Untrusted, and Roll back merges them again', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(CABLE, 'laptop', 'home')
  await testbed.device(TABLET, 'tablet')
  await testbed.device(WIFI, 'laptop')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await onTab(page, 'Devices')

  await row(page, /laptop/).filter({ hasText: 'Untrusted' }).click()
  const wifiSheet = page.getByRole('dialog', { name: 'laptop' })
  await wifiSheet.getByRole('button', { name: 'Same machine as…' }).click()
  const picker = page.getByRole('dialog', { name: 'Same machine as…' })
  const choices = picker.getByRole('button').filter({ hasNotText: /^$/ })
  await expect(choices).toHaveText([/laptop/, /tablet/])
  await choices.first().click()
  const ask = page.getByRole('alertdialog', { name: 'Same machine as laptop?' })
  await expect(ask).toHaveAccessibleDescription('It stays laptop, in Home.')
  await ask.getByRole('button', { name: 'Merge' }).click()

  // The Wi-Fi's sheet gives way to the machine's: the laptop known first, in Home, with both addresses.
  await expect(picker).toBeHidden()
  const machine = page.getByRole('dialog', { name: 'laptop' })
  const addresses = machine.getByRole('region', { name: 'Hardware addresses' })
  await expect(addresses).toContainText(CABLE)
  await expect(addresses).toContainText(WIFI)
  await expect(machine.getByRole('radio', { name: /Home/ })).toBeChecked()
  await expect.poll(() => groupOf(testbed, WIFI)).toBe('home')
  await expect(row(page, /laptop/)).toHaveCount(1)

  await addresses.getByRole('button', { name: 'Not this machine' }).click()
  await expect(addresses).toBeHidden()
  await expect.poll(() => groupOf(testbed, WIFI)).toBe('untrusted')
  await expect(row(page, /laptop/)).toHaveCount(2)
  await page.keyboard.press('Escape')

  await onTab(page, 'Home')
  await page.getByRole('main').getByRole('button', { name: 'History' }).click()
  const rows = page.getByRole('dialog', { name: 'History' }).getByRole('listitem')
  await expect(rows.first()).toHaveText(/Split 02:00:00:00:00:05 off device "laptop"/)
  await expect(rows.nth(1)).toHaveText(/Merged device "laptop" into device "laptop"/)
  const merged = (await rows.nth(1).textContent())!.match(/^Revision (\d+)/)![1]
  await rows.nth(1).getByRole('button').click()
  await page.getByRole('dialog', { name: `Revision ${merged}` }).getByRole('button', { name: `Roll back to revision ${merged}` }).click()
  await expect(rows.first()).toHaveText(new RegExp(`Rolled back to revision ${merged}`))
  await expect.poll(() => groupOf(testbed, WIFI)).toBe('home')
})
