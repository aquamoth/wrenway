// A device moved to another access group, at phone width: alone on one of the box's ports, the
// core has the simulator drop that port's link at once, so the device asks for its new group's
// address; behind a switch (two devices on one port, an inferred switch) nothing drops, and the
// device follows at its next renewal; on a reported switch that has asked the box RADIUS, the core
// has the simulator send that switch a RADIUS Disconnect for it instead. Until a device has its
// address from its group's subnet (`lease --in-subnet`), its row, its sheet and its mark on the map say
// it is moving there, and by when; past then, that it didn't follow (#197).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const PRINTER = '02:00:00:00:00:03'

/** Every port the core had the simulator drop the link of, in order. */
async function bounced(testbed: Testbed) {
  return JSON.parse(await testbed.sim('show')).bounced as number[]
}

/** Opens the device named `name` from the Devices tab, and taps `group` on its sheet. */
async function moveTo(page: Page, name: string, group: string) {
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await page.getByRole('main').getByRole('button', { name: new RegExp(name) }).click()
  const sheet = page.getByRole('dialog', { name })
  const chooser = sheet.getByRole('radiogroup', { name: 'Access group' })
  await chooser.getByRole('radio', { name: group }).click()
  await expect(chooser.getByRole('radio', { name: group })).toBeChecked()
  await page.keyboard.press('Escape')
  await expect(sheet).toHaveCount(0)
}

test('a tablet alone on a port has its port bounced when moved, and a laptop behind a switch does not', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('lease', TABLET, '--hostname', 'tablet', '--port', '3')
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--port', '2')
  await testbed.sim('lease', PRINTER, '--hostname', 'printer', '--port', '2')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  await moveTo(page, 'tablet', 'Home')
  await expect.poll(() => bounced(testbed)).toEqual([3])

  await moveTo(page, 'laptop', 'Home')
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).dhcp.groups[0].devices).toContain(LAPTOP)
  expect(await bounced(testbed)).toEqual([3])
})

const HALL_SWITCH = '02:00:00:00:00:21'
const DESKTOP = '02:00:00:00:00:04'

/** Every RADIUS Disconnect the core had the simulator send, in order. */
async function disconnected(testbed: Testbed) {
  return JSON.parse(await testbed.sim('show')).disconnected as { client: string; hardware_address: string }[]
}

/** Once the core has found the switch named `name`, trusts and checks it, as its sheet does. */
async function trustFound(testbed: Testbed, name: string) {
  const item = await testbed.found(name)
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${item.id}`, { spec: { trusted: true } })).status).toBe(200)
  await testbed.setUpByHand(item.id)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${item.id}/check`)).status).toBe(200)
  return item.id
}

/** The item each device is attached to, by its name. */
async function attachedTo(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/devices')
  const items = (body as { items: { spec: { name: string }; status: { attachment_point?: { item: string } | null } }[] }).items
  return Object.fromEntries(items.map((d) => [d.spec.name, d.status.attachment_point?.item]))
}

test('a desktop on a reported switch that asked RADIUS gets a RADIUS Disconnect there when moved, and a laptop before it asked does not', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '4')
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--on', HALL_SWITCH, '--port', '1')
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--on', HALL_SWITCH, '--port', '2')
  const hall = await trustFound(testbed, 'hall-switch')
  await expect.poll(() => attachedTo(testbed)).toMatchObject({ desktop: hall, laptop: hall })
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).radius?.clients).toEqual(['127.0.3.10'])
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  // The switch hasn't asked RADIUS yet: the laptop follows at its next renewal, as behind any switch.
  await moveTo(page, 'laptop', 'Home')
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).dhcp.groups[0].devices).toContain(LAPTOP)
  expect(await disconnected(testbed)).toEqual([])

  await testbed.sim('radius', '127.0.3.10', DESKTOP, '--port', '1')
  await moveTo(page, 'desktop', 'Home')

  await expect.poll(() => disconnected(testbed)).toEqual([{ client: '127.0.3.10', hardware_address: DESKTOP }])
  expect(await bounced(testbed)).toEqual([])
})

/** The laptop's `moving` status, as the API has it. */
async function moving(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/devices')
  const items = (body as { items: { status: { hardware_addresses: string[]; ip_address?: string | null; moving?: { by: string; overdue: boolean } | null } }[] }).items
  return items.find((d) => d.status.hardware_addresses.includes(LAPTOP))?.status
}

/** Whether the simulator's DHCP area serves the laptop from the access group `group`'s subnet. */
async function servedIn(testbed: Testbed, group: string) {
  const groups = (JSON.parse(await testbed.sim('show')).dhcp?.groups ?? []) as { id: string; devices: string[] }[]
  return groups.find((g) => g.id === group)?.devices.includes(LAPTOP) ?? false
}

test('a device on its old subnet says it is moving to its group until it renews there, and past its lease end that it did not follow', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  // New, it gets its very first address from Untrusted's subnet, where the core places it: it isn't moving (#206).
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--port', '2', '--in-subnet')
  await expect.poll(() => servedIn(testbed, 'untrusted')).toBe(true)
  expect((await moving(testbed))?.moving ?? null).toBeNull()
  const id = ((await testbed.get('/api/v1/devices')).body as { items: { id: string; spec: { name: string } }[] }).items.find((d) => d.spec.name === 'laptop')!.id

  // Moved to Visitors, it holds its address from Untrusted's subnet until it renews: it is moving.
  expect((await testbed.request('PATCH', `/api/v1/devices/${id}`, { spec: { group: 'visitors' } })).status).toBe(200)
  await expect.poll(async () => (await moving(testbed))?.moving?.overdue).toBe(false)
  const by = (await moving(testbed))!.moving!.by
  const old = (await moving(testbed))!.ip_address!
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  const row = page.getByRole('main').getByRole('button', { name: /laptop/ })
  await expect(row).toContainText(`Moving to Visitors · new address by ${by.split('T')[1].slice(0, 5)}`)
  await row.click()
  const sheet = page.getByRole('dialog', { name: 'laptop' })
  await expect(sheet).toContainText(`${old} (old · Untrusted)`)
  await page.keyboard.press('Escape')

  // On the map, its group's mark says so.
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Network' }).click()
  await expect(page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /^laptop Visitors · moving, by / })).toBeVisible()

  // It renews into Visitors' subnet: it has arrived.
  await expect.poll(() => servedIn(testbed, 'visitors')).toBe(true)
  await testbed.sim('lease', LAPTOP, '--in-subnet')
  await expect.poll(async () => (await moving(testbed))?.moving ?? null).toBeNull()
  const arrived = page.getByRole('list', { name: 'Network' }).getByRole('button', { name: 'laptop Visitors', exact: true })
  await expect(arrived).toBeVisible()
  await arrived.click()
  await expect(sheet).toContainText((await moving(testbed))!.ip_address!)
  await expect(sheet).not.toContainText(old)
  await expect(sheet).not.toContainText('(old')
  await page.keyboard.press('Escape')

  // Moved to Home, it never renews: past its lease end it didn't follow.
  expect((await testbed.request('PATCH', `/api/v1/devices/${id}`, { spec: { group: 'home' } })).status).toBe(200)
  await expect.poll(async () => (await moving(testbed))?.moving?.overdue).toBe(false)
  const due = new Date(Date.parse((await moving(testbed))!.moving!.by) + 60_000).toISOString()
  await testbed.sim('clock', due)
  await expect.poll(async () => (await moving(testbed))?.moving?.overdue).toBe(true)
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await expect(row).toContainText('Still on its old address')
  await row.click()
  await expect(sheet).toContainText('(old · Visitors)')
  await expect(sheet.getByRole('alert')).toContainText("It didn't take its new address in Home")
})
