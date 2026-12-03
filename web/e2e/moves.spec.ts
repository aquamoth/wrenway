// A device moved to another access group, at phone width: alone on one of the box's ports, the
// core has the simulator drop that port's link at once, so the device asks for its new group's
// address; behind a switch (two devices on one port, an inferred switch) nothing drops, and the
// device follows at its next renewal; on a reported switch that has asked the box RADIUS, the core
// has the simulator send that switch a RADIUS Disconnect for it instead.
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

/** Has the core scan the network, then checks and trusts the switch named `name`, as its sheet does. */
async function scanAndTrust(testbed: Testbed, name: string) {
  const { body: job } = await testbed.request('POST', '/api/v1/infrastructure/scan')
  const path = `/api/v1/jobs/${(job as { id: string }).id}`
  await expect.poll(async () => ((await testbed.get(path)).body as { status: { state: string } }).status.state).not.toBe('running')
  const items = ((await testbed.get('/api/v1/infrastructure')).body as { items: { id: string; spec: { name: string } }[] }).items
  const item = items.find((i) => i.spec.name === name)!
  expect((await testbed.request('POST', `/api/v1/infrastructure/${item.id}/check`)).status).toBe(200)
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${item.id}`, { spec: { trusted: true } })).status).toBe(200)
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
  const hall = await scanAndTrust(testbed, 'hall-switch')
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
