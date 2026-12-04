// The plan on the Network tab at phone width (#151): a reported switch's hand-setup steps, worked out
// from its links, with the router's address and the RADIUS secret; and the anomalies, where the
// network doesn't carry out the plan, drawn orange on the item, port or cable they are on, each with
// why, a fix and Accept in the item's sheet. Accepting one closes it; a switch that asks the router's
// RADIUS server puts its devices on their VLAN, which closes its own. A cable slower than both its
// ends can (#152) shows its speed on its wire, orange, and its anomaly in the sheet of the device or
// switch at its end. What counts as an anomaly is the plan's unit tests' (crates/core/src/plan.rs).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const DESKTOP = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const PRINTER = '02:00:00:00:00:04'
const HALL_SWITCH = '02:00:00:00:00:21'
/** Orange, needing attention. */
const ORANGE = '#f97316'

const scheme = (page: Page) => page.getByRole('list', { name: 'Network' })
const item = (page: Page, name: string) => scheme(page).getByRole('listitem').filter({ has: page.getByRole('button', { name, exact: true }) })
const tap = (page: Page, name: string) => item(page, name).getByRole('button', { name, exact: true }).click()
/** The hall switch's outline, drawn orange while an anomaly is open on it. */
const outlined = (page: Page) => item(page, 'hall-switch').locator(`rect[stroke="${ORANGE}"]`)
/** The cables drawn orange: those leaving a port with an open anomaly. */
const orangeCables = (page: Page) => page.locator(`svg polyline[stroke="${ORANGE}"]`)

type Switch = { id: string; spec: { name: string }; status: { hand_setup: { radius_server: string; radius_secret: string; vlans: number[] } } }

/**
 * An activated appliance with the hall switch, reported, on the box's port 3 by its port 8: the
 * desktop alone on its port 1, the laptop and the printer behind an unmanaged switch on its port 2.
 * The switch hasn't asked the router's RADIUS server yet. With `slowDesktop`, the desktop's cable is
 * slow. Gives the phone on the Network tab, moved to the hall switch, and the switch as the API has it.
 */
async function household(testbed: Testbed, { slowDesktop = false } = {}): Promise<{ page: Page; hall: Switch }> {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  // The desktop's cable runs at 100 Mbit/s although both ends can do 1 Gbit/s, as the switch tells
  // over MAU-MIB.
  if (slowDesktop) await testbed.sim('speed', '1', '100', '--can', '1000', '--on', HALL_SWITCH)
  await testbed.activate()
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--on', HALL_SWITCH, '--port', '1')
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--on', HALL_SWITCH, '--port', '2')
  await testbed.sim('lease', PRINTER, '--hostname', 'printer', '--on', HALL_SWITCH, '--port', '2')
  const { body: job } = await testbed.request('POST', '/api/v1/infrastructure/scan')
  const jobPath = `/api/v1/jobs/${(job as { id: string }).id}`
  await expect.poll(async () => ((await testbed.get(jobPath)).body as { status: { state: string } }).status.state).not.toBe('running')
  const listed = ((await testbed.get('/api/v1/infrastructure')).body as { items: Switch[] }).items.find((i) => i.spec.name === 'hall-switch')!
  expect((await testbed.request('POST', `/api/v1/infrastructure/${listed.id}/check`)).status).toBe(200)
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${listed.id}`, { spec: { trusted: true } })).status).toBe(200)
  const path = `/api/v1/infrastructure/${listed.id}`
  await expect.poll(async () => !!((await testbed.get(path)).body as Switch).status.hand_setup).toBe(true)
  const hall = (await testbed.get(path)).body as Switch
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await tap(page, 'hall-switch')
  await expect(page.getByRole('navigation', { name: 'Path' })).toHaveText('Router›hall-switch')
  return { page, hall }
}

test('a reported switch’s sheet holds its hand-setup steps, with the router’s address and the RADIUS secret', async ({ testbed }) => {
  const { page, hall } = await household(testbed)
  const { radius_server, radius_secret, vlans } = hall.status.hand_setup

  await tap(page, 'hall-switch')
  await page.getByRole('dialog', { name: 'hall-switch' }).getByRole('button', { name: 'Hand-setup steps' }).click()

  const steps = page.getByRole('dialog', { name: 'Hand-setup steps' }).getByRole('listitem')
  await expect(steps).toHaveText([
    `Port 8: trunk. The LAN untagged (VLAN 1), VLANs ${vlans.slice(0, -1).join(', ')} and ${vlans.at(-1)} tagged.`,
    'Ports 1, 3, 4, 5, 6 and 7: MAC authentication (MAB) against the router.',
    'Port 2: the LAN untagged, no MAC authentication.',
    new RegExp(`^RADIUS server: ${radius_server.replaceAll('.', '\\.')}, port 1812, with this secret:${radius_secret}`),
    'RADIUS Disconnect (dynamic authorization) on, from the router, port 3799.',
  ])
  expect(radius_secret).toMatch(/^[a-z0-9]{24}$/)
})

test('the owner sees anomalies in orange on the switch and the shared port’s cable, and accepts one, which closes it', async ({ testbed }) => {
  const { page, hall } = await household(testbed)

  // The switch puts no device on its group's VLAN, and the laptop and the printer share its port 2.
  await expect(outlined(page)).toHaveCount(1)
  await expect(orangeCables(page)).toHaveCount(1)
  await tap(page, 'hall-switch')
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  const shared = sheet.getByRole('listitem').filter({ hasText: 'Several devices share port 2' })
  await expect(shared).toHaveText('Several devices share port 2, so they are kept apart by address only.Give each its own port.Accept')
  await expect(sheet.getByText("This switch can't put devices on their group's VLAN, so its devices are kept apart by address only.")).toBeVisible()

  await shared.getByRole('button', { name: 'Accept' }).click()

  await expect(shared).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(orangeCables(page)).toHaveCount(0)
  await expect(outlined(page)).toHaveCount(1)
  const { body } = await testbed.get('/api/v1/revisions')
  expect((body as { items: { status: { summary: string } }[] }).items[0].status.summary).toBe('Accepted that several devices share port 2 of switch "hall-switch"')
  expect((await testbed.get(`/api/v1/anomalies/shared_port:${hall.id}:2`)).body).toMatchObject({ spec: { accepted: true } })
})

test('once the switch asks the router’s RADIUS server, its devices are on their VLAN and its anomaly closes', async ({ testbed }) => {
  const { page } = await household(testbed)
  await expect(outlined(page)).toHaveCount(1)
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).radius?.clients).toEqual(['127.0.3.10'])

  await testbed.sim('radius', '127.0.3.10', DESKTOP, '--port', '1')

  await expect(outlined(page)).toHaveCount(0)
  await scheme(page).getByRole('button', { name: /^desktop / }).click()
  await expect(page.getByRole('dialog', { name: 'desktop' }).getByText('Strong')).toBeVisible()
})

/** A slow cable's speed, on its wire. */
const speedBadge = (page: Page, said: string) => page.getByRole('img', { name: `Runs at ${said}, slower than both ends can` })

test('a cable slower than both its ends can shows its speed on the wire, and the device’s sheet says why, until accepted', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('lease', '02:00:00:00:00:06', '--hostname', 'television', '--port', '3')
  await testbed.sim('speed', '3', '100', '--can', '1000')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')

  await expect(speedBadge(page, '100 Mbit/s')).toHaveText('100M')
  await expect(orangeCables(page)).toHaveCount(1)
  await scheme(page).getByRole('button', { name: /^television / }).click()
  const sheet = page.getByRole('dialog', { name: 'television' })
  const slow = sheet.getByRole('listitem').filter({ hasText: 'Port 3 runs at' })
  await expect(slow).toHaveText('Port 3 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.Try another cable, or another port.Accept')

  await slow.getByRole('button', { name: 'Accept' }).click()

  await expect(slow).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(speedBadge(page, '100 Mbit/s')).toHaveCount(0)
  await expect(orangeCables(page)).toHaveCount(0)
  const { body } = await testbed.get('/api/v1/revisions')
  expect((body as { items: { status: { summary: string } }[] }).items[0].status.summary).toBe('Accepted that the cable on port 3 of the router runs slower than both its ends can')
})

test('a slow cable on a reported switch’s port, as the switch tells over MAU-MIB, is shown on its wire and in both sheets', async ({ testbed }) => {
  const { page } = await household(testbed, { slowDesktop: true })

  await expect(speedBadge(page, '100 Mbit/s')).toHaveText('100M')
  await tap(page, 'hall-switch')
  const why = 'Port 1 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.'
  await expect(page.getByRole('dialog', { name: 'hall-switch' }).getByText(why)).toBeVisible()
  await page.keyboard.press('Escape')
  await scheme(page).getByRole('button', { name: /^desktop / }).click()
  await expect(page.getByRole('dialog', { name: 'desktop' }).getByText(why)).toBeVisible()
})
