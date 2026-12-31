// Adding a new device to an access group with its code (#451): the group's sheet has "+ Add a device",
// which shows the household's Wi-Fi code. While it shows, a phone nobody has seen before that joins the
// Wi-Fi goes straight into the group, and the sheet says who came, with Undo. Once time is up, or the
// sheet is gone, a new device lands in Untrusted as ever.
import type { Page } from '@playwright/test'
import { qrCode, wifiText } from '../src/wifi/wifiCode'
import { expect, test, type Testbed } from './testbed'

const PHONE = '02:00:00:00:00:51'
const TABLET = '02:00:00:00:00:52'

/** An activated appliance with an access point, so with Wi-Fi, and a signed-in phone on `group`'s sheet. */
async function onGroup(testbed: Testbed, group: string): Promise<Page> {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await expect.poll(async () => (await testbed.get('/api/v1/wifi')).status, 'found during setup, the access point brings the Wi-Fi in').toBe(200)
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await openGroup(page, group)
  return page
}

const openGroup = (page: Page, group: string) => page.getByRole('main').getByRole('button', { name: new RegExp(`^${group}`) }).first().click()
const addTo = (page: Page, group: string) => page.getByRole('dialog', { name: `Add a device to ${group}` })
const code = (page: Page) => page.getByRole('img', { name: /QR code to join/ })

/** The access group a device is in, as the appliance has it. */
async function groupOf(testbed: Testbed, name: string): Promise<string | undefined> {
  const { items } = (await testbed.get('/api/v1/devices')).body as { items: { spec: { name: string; group: string } }[] }
  return items.find((device) => device.spec.name === name)?.spec.group
}

const doorIsOpen = async (testbed: Testbed) => (await testbed.get('/api/v1/open-door')).status === 200

test('a new phone that joins while the code shows is in the group, and Undo puts it in Untrusted', async ({ testbed }) => {
  const page = await onGroup(testbed, 'Visitors')
  const { spec: wifi } = (await testbed.get('/api/v1/wifi')).body as { spec: { name: string; password: string } }

  await page.getByRole('dialog', { name: 'Visitors' }).getByRole('button', { name: '+ Add a device' }).click()

  const sheet = addTo(page, 'Visitors')
  await expect(code(page).locator('path')).toHaveAttribute('d', qrCode(wifiText(wifi.name, wifi.password)).path)
  await expect(sheet.getByText(/^4:5\d left$/)).toBeVisible()
  await testbed.device(PHONE, 'iPhone')
  await testbed.device(TABLET, 'tablet')
  await expect(sheet.getByText('In Visitors')).toHaveCount(2)
  await expect(sheet.getByRole('status')).toContainText(/iPhone.*tablet/)

  await sheet.getByRole('button', { name: 'Undo iPhone' }).click()

  await expect(sheet.getByText('In Untrusted')).toBeVisible()
  await expect(sheet.getByRole('button', { name: 'Undo iPhone' })).toHaveCount(0)
  expect(await groupOf(testbed, 'iPhone')).toBe('untrusted')
  await sheet.getByRole('button', { name: 'Done' }).click()
  await expect(page.getByRole('dialog')).toHaveCount(1)
  await expect(page.getByRole('dialog', { name: 'Visitors' }).getByRole('button', { name: /tablet/ })).toBeVisible()
  await expect.poll(() => doorIsOpen(testbed)).toBe(false)
  await testbed.device('02:00:00:00:00:53', 'stranger')
  expect(await groupOf(testbed, 'stranger')).toBe('untrusted')
})

test('when time is up the code is gone, and one tap shows it again', async ({ testbed }) => {
  const page = await onGroup(testbed, 'Home')
  await page.getByRole('dialog', { name: 'Home' }).getByRole('button', { name: '+ Add a device' }).click()
  await expect(code(page)).toBeVisible()

  // The box's clock says five minutes have passed.
  await testbed.sim('clock', '2040-01-07T12:00:00Z')

  await expect(code(page)).toHaveCount(0)
  const sheet = addTo(page, 'Home')
  await expect(sheet.getByText('The code is off.')).toBeVisible()
  await testbed.device(TABLET, 'tablet')
  expect(await groupOf(testbed, 'tablet')).toBe('untrusted')
  await sheet.getByRole('button', { name: 'Show the code again' }).click()
  await expect(code(page)).toBeVisible()
  await testbed.device(PHONE, 'iPhone')
  await expect(sheet.getByText('In Home')).toBeVisible()
  expect(await groupOf(testbed, 'iPhone')).toBe('home')
})

test('a page that goes away turns its code off', async ({ testbed }) => {
  const page = await onGroup(testbed, 'Visitors')
  await page.getByRole('dialog', { name: 'Visitors' }).getByRole('button', { name: '+ Add a device' }).click()
  await expect(code(page)).toBeVisible()
  expect(await doorIsOpen(testbed)).toBe(true)

  await page.goto('about:blank')

  await expect.poll(() => doorIsOpen(testbed)).toBe(false)
})

test('Untrusted has no code, and Home has', async ({ testbed }) => {
  const page = await onGroup(testbed, 'Untrusted')
  await expect(page.getByRole('dialog', { name: 'Untrusted' }).getByRole('heading', { name: 'Devices' })).toBeVisible()
  await expect(page.getByRole('button', { name: '+ Add a device' })).toHaveCount(0)

  await page.keyboard.press('Escape')
  await openGroup(page, 'Home')
  await expect(page.getByRole('button', { name: '+ Add a device' })).toBeVisible()
})

test('with no Wi-Fi there is no code to show', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await openGroup(page, 'Home')

  await expect(page.getByRole('dialog', { name: 'Home' }).getByRole('heading', { name: 'Devices' })).toBeVisible()
  await expect(page.getByRole('button', { name: '+ Add a device' })).toHaveCount(0)
})
