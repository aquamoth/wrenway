// Addresses reserved for a device (#496), at phone width: on the device's own sheet, and in the list the
// Devices tab opens, also for a device that is offline and for one the router has never seen, which turns
// up in the group it was entered in, under its name. Only the part of an address after the group's network is typed.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const HUB = '02:00:00:00:00:61'
const CAMERA = '02:00:00:00:00:62'
const TABLET = '02:00:00:00:00:63'

/** An activated appliance whose group for the smart home has the subnet the old network had, and a phone on its Devices tab. */
async function devicesTab(testbed: Testbed) {
  await testbed.start()
  await testbed.activate()
  await testbed.request('POST', '/api/v1/groups', { spec: { name: 'Smart home', subnet: '192.168.50.0/24' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  return page
}

const openList = async (page: Page) => {
  await page.getByRole('main').getByRole('button', { name: 'Reserved addresses' }).click()
  return page.getByRole('dialog', { name: 'Reserved addresses' })
}
const field = (page: Page) => page.getByRole('textbox', { name: 'Reserved address' })
/** What stands in front of a field: the network's part of the address. */
const network = (page: Page, name: string) => page.getByRole('textbox', { name, exact: true }).locator('xpath=preceding-sibling::label')
/** The addresses the HAL keeps, each for its hardware address, or for nobody. */
const kept = async (testbed: Testbed) =>
  (JSON.parse(await testbed.sim('show')).dhcp.reserved as { hardware_address: string | null; ip_address: string }[]).map((r) => [r.hardware_address, r.ip_address])

test('an address is reserved for a device never seen, which turns up there under its name, and is removed again', async ({ testbed }) => {
  const page = await devicesTab(testbed)
  const list = await openList(page)
  await expect(list.getByText('None yet.')).toBeVisible()

  await list.getByRole('button', { name: '+ Reserve an address' }).click()
  const sheet = page.getByRole('dialog', { name: 'Reserve an address' })
  await expect(sheet.getByRole('button', { name: 'Reserve · needs a device' })).toBeDisabled()
  await sheet.getByRole('combobox', { name: 'Device' }).selectOption('One not seen yet')
  await sheet.getByRole('textbox', { name: 'Hardware address' }).fill('02-00-00-00-00-61')
  await sheet.getByRole('textbox', { name: 'Name' }).fill('Smart-home hub')
  await expect(sheet.getByRole('button', { name: 'Reserve · needs an access group' })).toBeDisabled()
  await sheet.getByRole('combobox', { name: 'Access group' }).selectOption('Smart home')
  await expect(network(page, 'Address')).toHaveText('192.168.50.')
  await sheet.getByRole('textbox', { name: 'Address', exact: true }).fill('1')
  await sheet.getByRole('button', { name: 'Reserve', exact: true }).click()
  await expect(sheet.getByRole('button', { name: "Reserve · 192.168.50.1 is the router's own address in Smart home." })).toBeVisible()
  await sheet.getByRole('textbox', { name: 'Address', exact: true }).fill('20')
  await sheet.getByRole('button', { name: 'Reserve', exact: true }).click()

  await expect(sheet).toHaveCount(0)
  const row = list.getByRole('button', { name: /^Smart-home hub/ })
  await expect(row).toContainText('192.168.50.20 · Not seen yet')
  await expect(row).toContainText('Smart home')
  expect(await kept(testbed)).toEqual([[HUB, '192.168.50.20']])

  await testbed.sim('lease', HUB, '--hostname', 'hub-7f3a', '--port', '2', '--in-subnet')
  await expect(row).not.toContainText('Not seen yet')
  await page.keyboard.press('Escape')
  await page.getByRole('main').getByRole('button', { name: /^Smart-home hub/ }).click()
  await expect(page.getByRole('dialog', { name: 'Smart-home hub' }).getByText('192.168.50.20', { exact: true })).toBeVisible()
  await expect(network(page, 'Reserved address')).toHaveText('192.168.50.')
  await expect(field(page)).toHaveValue('20')
  await page.keyboard.press('Escape')

  await (await openList(page)).getByRole('button', { name: /^Smart-home hub/ }).click()
  await page.getByRole('dialog', { name: 'Smart-home hub' }).getByRole('button', { name: 'Remove' }).click()
  await page.getByRole('alertdialog', { name: 'Remove 192.168.50.20?' }).getByRole('button', { name: 'Remove' }).click()
  await expect(list.getByText('None yet.')).toBeVisible()
  expect(await kept(testbed)).toEqual([])
  await page.keyboard.press('Escape')
  await expect(page.getByRole('main').getByRole('button', { name: /^Smart-home hub/ }), 'it stays in its group').toContainText('Smart home')
})

test('a device that is offline is picked by its name, and its address is changed in the list', async ({ testbed }) => {
  const page = await devicesTab(testbed)
  await testbed.device(CAMERA, 'camera', '1')
  await testbed.device(TABLET, 'tablet')
  // Offline in Untrusted, it isn't listed on the tab.
  await testbed.sim('leave', TABLET)
  await testbed.sim('leave', CAMERA)
  await expect(page.getByRole('main').getByRole('button', { name: /^camera/ })).toContainText('Offline')
  const list = await openList(page)
  await list.getByRole('button', { name: '+ Reserve an address' }).click()
  const sheet = page.getByRole('dialog', { name: 'Reserve an address' })
  await expect(sheet.getByRole('option')).toHaveText(['Choose a device', 'One not seen yet', 'camera', 'tablet'])

  await sheet.getByRole('combobox', { name: 'Device' }).selectOption('camera')
  await sheet.getByRole('textbox', { name: 'Address', exact: true }).fill('30')
  await sheet.getByRole('button', { name: 'Reserve', exact: true }).click()
  await expect.poll(() => kept(testbed)).toEqual([[CAMERA, '192.168.50.30']])

  await list.getByRole('button', { name: /^camera/ }).click()
  // A whole address, as one pasted, is itself.
  await field(page).fill('192.168.50.31')
  await field(page).press('Enter')
  await expect.poll(() => kept(testbed)).toEqual([[CAMERA, '192.168.50.31']])
  await expect(field(page)).toHaveValue('31')
  await testbed.sim('lease', CAMERA, '--port', '2', '--in-subnet')
  await expect(page.getByRole('dialog', { name: 'camera' }).getByText('Online')).toBeVisible()
  await expect.poll(async () => ((await testbed.get('/api/v1/devices')).body as { items: { status: { ip_address: string } }[] }).items[0].status.ip_address).toBe('192.168.50.31')
})

test('a device keeps the address it has at a tap on its sheet, which waits while it is in another group', async ({ testbed }) => {
  const page = await devicesTab(testbed)
  const id = await testbed.device(CAMERA, 'camera', '1')
  await testbed.sim('lease', CAMERA, '--port', '2', '--in-subnet')
  await page.getByRole('main').getByRole('button', { name: /^camera/ }).click()
  await expect(field(page)).toHaveValue('')
  const keep = page.getByRole('button', { name: /^Keep 192\.168\.50\./ })
  const address = (await keep.textContent())!.replace('Keep ', '')

  await keep.click()

  await expect(field(page)).toHaveValue(address.split('.')[3])
  await expect(keep).toHaveCount(0)
  await expect.poll(() => kept(testbed)).toEqual([[CAMERA, address]])

  // One no device can have is refused in the router's words.
  await field(page).fill('1')
  await field(page).press('Enter')
  await expect(page.getByText("192.168.50.1 is the router's own address in Smart home.")).toBeVisible()
  await expect(field(page)).toHaveAttribute('aria-invalid', 'true')

  await testbed.request('PATCH', `/api/v1/devices/${id}`, { spec: { group: 'home' } })
  await expect(page.getByText(`${address} only in Smart home`)).toBeVisible()
  await expect(field(page), 'for one in the group it is in now').toHaveValue('')
  await expect(network(page, 'Reserved address')).not.toHaveText('192.168.50.')
  expect(await kept(testbed), 'nobody else gets it').toEqual([[null, address]])
  await page.keyboard.press('Escape')
  await expect((await openList(page)).getByRole('button', { name: /^camera/ })).toContainText(`${address} · Now in Home`)
  await page.keyboard.press('Escape')
  await testbed.request('PATCH', `/api/v1/devices/${id}`, { spec: { group: '1' } })
  await page.getByRole('main').getByRole('button', { name: /^camera/ }).click()
  await expect(field(page)).toHaveValue(address.split('.')[3])

  // The group's new subnet takes it along.
  await testbed.request('PATCH', '/api/v1/groups/1', { spec: { subnet: '10.20.0.0/16' } })
  await expect(network(page, 'Reserved address')).toHaveText('10.20.')
  await expect(field(page)).toHaveValue(`0.${address.split('.')[3]}`)
  await expect.poll(() => kept(testbed)).toEqual([[CAMERA, `10.20.0.${address.split('.')[3]}`]])

  await field(page).fill('')
  await field(page).press('Enter')
  await expect.poll(() => kept(testbed)).toEqual([])
  expect(((await testbed.get('/api/v1/reserved-addresses')).body as { items: unknown[] }).items).toEqual([])
})
