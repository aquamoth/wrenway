// The plan on the Network tab at phone width (#151): a reported switch's hand-setup steps, worked out
// from its links, with the router's address and the RADIUS secret; and the anomalies, where the
// network doesn't carry out the plan, drawn orange on the item, port or cable they are on, each with
// why and a fix in the item's sheet. A limitation the household may live with has a button that
// names what accepting it keeps (#159), which closes it; a fault has none, and clears itself once
// fixed. A switch shows it doesn't put devices on their VLAN only once a device connects on it
// without it asking the router's RADIUS server, and one that asks closes that. A cable slower than
// both its ends can (#152) shows its speed on its wire, orange, and its anomaly in the sheet of the
// device or switch at its end. What counts as an anomaly is the plan's unit tests'
// (crates/core/src/plan.rs).
import type { Locator, Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const DESKTOP = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const PRINTER = '02:00:00:00:00:04'
const HALL_SWITCH = '02:00:00:00:00:21'
/** Orange, needing attention. */
const ORANGE = '#f97316'

const map = (page: Page) => page.getByRole('list', { name: 'Network' })
const item = (page: Page, name: string) => map(page).getByRole('listitem').filter({ has: page.getByRole('button', { name, exact: true }) })
const tap = (page: Page, name: string) => item(page, name).getByRole('button', { name, exact: true }).click()
/** The hall switch's disc, outlined orange while an anomaly is open on it. */
const outlined = (page: Page) => item(page, 'hall-switch').locator(`circle[stroke="${ORANGE}"]`)
/** The lines drawn orange: those leaving a port with an open anomaly. */
const orangeCables = (page: Page) => page.locator(`svg line[stroke="${ORANGE}"]`)

type Switch = { id: string; spec: { name: string }; status: { hand_setup: { radius_server: string; radius_secret: string; vlans: number[]; infrastructure_subnet: string } } }

/** Checks the hall switch again, which has the router read every reported switch again at once. */
async function readAgain(testbed: Testbed, hall: Switch) {
  expect((await testbed.request('POST', `/api/v1/infrastructure/${hall.id}/check`)).status).toBe(200)
}

/**
 * An activated appliance with the hall switch, reported, on the box's port 3 by its port 8: the
 * desktop alone on its port 1, the laptop and the printer behind an unmanaged switch on its port 2.
 * Reached by cable, it is trusted from the moment it is found (#203), and it hasn't asked the
 * router's RADIUS server yet; `setUp` runs before it is set up by hand and checked. Gives the phone on the Network tab, moved to the hall switch, and the switch as the API
 * has it.
 */
async function household(testbed: Testbed, setUp?: () => Promise<void>): Promise<{ page: Page; hall: Switch }> {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.activate()
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--on', HALL_SWITCH, '--port', '1')
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--on', HALL_SWITCH, '--port', '2')
  await testbed.sim('lease', PRINTER, '--hostname', 'printer', '--on', HALL_SWITCH, '--port', '2')
  await setUp?.()
  type Device = { status: { online: boolean; hardware_addresses: string[] } }
  const online = async () => ((await testbed.get('/api/v1/devices')).body as { items: Device[] }).items.filter((d) => d.status.online).flatMap((d) => d.status.hardware_addresses)
  await expect.poll(online).toEqual(expect.arrayContaining([DESKTOP, LAPTOP, PRINTER]))
  const listed = await testbed.found('hall-switch')
  await testbed.setUpByHand(listed.id)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${listed.id}/check`)).status).toBe(200)
  const path = `/api/v1/infrastructure/${listed.id}`
  await expect.poll(async () => !!((await testbed.get(path)).body as Switch).status.hand_setup).toBe(true)
  const hall = (await testbed.get(path)).body as Switch
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await tap(page, 'hall-switch')
  await expect(item(page, 'hall-switch').locator('[aria-current="true"]')).toHaveCount(1)
  return { page, hall }
}

test('a reported switch’s sheet holds its hand-setup steps, with the router’s address and the RADIUS secret', async ({ testbed }) => {
  const { page, hall } = await household(testbed)
  const { radius_server, radius_secret, vlans, infrastructure_subnet } = hall.status.hand_setup

  await tap(page, 'hall-switch')
  await page.getByRole('dialog', { name: 'hall-switch' }).getByRole('button', { name: /^(Set up by hand|Hand-setup steps)$/ }).click()

  const steps = page.getByRole('dialog', { name: 'Hand-setup steps' }).getByRole('listitem')
  await expect(steps).toHaveText([
    /^Turn off the SNMP community public\. Turn on SNMP v2c, read-only, with this community:[a-z2-9]{16}$/,
    `Port 8: trunk. The LAN untagged (VLAN 1), VLANs ${vlans.slice(0, -1).join(', ')} and ${vlans.at(-1)} tagged.`,
    'Ports 1, 3, 4, 5, 6 and 7: MAC authentication (MAB) against the router, if the switch supports it. If not: the LAN untagged, and skip the RADIUS steps.',
    'Port 2: the LAN untagged, no MAC authentication.',
    new RegExp(`^If it supports MAB, the RADIUS server: ${radius_server.replaceAll('.', '\\.')}, port 1812, with this secret:${radius_secret}`),
    'If it supports MAB, RADIUS Disconnect (dynamic authorization) on, from the router, port 3799.',
    `Management VLAN: 99, the Infrastructure network (${infrastructure_subnet}). Leave the switch's address on DHCP (recommended): the router hands it one there and keeps track of it. A fixed address in that subnet works too. Set this last: the switch moves off the LAN.`,
  ])
  expect(radius_secret).toMatch(/^[a-z0-9]{24}$/)
  // The router answers RADIUS at its address in the Infrastructure network, whose VLAN the trunk carries.
  expect([radius_server.replace(/\.1$/, '.0/24'), vlans.at(-1)]).toEqual([infrastructure_subnet, 99])
})

/** The desktop leaves the network and comes back where it was, on the hall switch's port 1: it connects again. */
async function reconnect(testbed: Testbed) {
  await testbed.sim('leave', DESKTOP)
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop')
}

test('the owner sees anomalies in orange on the switch and the shared port’s cable, and keeps one, which closes it', async ({ testbed }) => {
  const { page, hall } = await household(testbed)
  // The laptop and the printer share the switch's port 2. Trusted from the moment it was found
  // (#203), the switch has had devices connect on it without asking the router's RADIUS server, so
  // it shows at once that it doesn't put devices on their group's VLAN.
  await expect(orangeCables(page)).toHaveCount(1)
  await expect(outlined(page)).toHaveCount(1)
  await tap(page, 'hall-switch')
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  const shared = sheet.getByRole('listitem').filter({ hasText: 'Several devices share port 2' })
  await expect(shared).toHaveText('Several devices share port 2, so they are kept apart by address only.Give each its own port.Leave them on one port')
  await expect(sheet.getByRole('listitem').filter({ hasText: "This switch can't put devices" })).toHaveText(
    "This switch can't put devices on their group's VLAN, so its devices are kept apart by address only.If it can do MAC authentication (MAB), set it up by its hand-setup steps.Keep apart by address only",
  )
  // Both are limitations, under its details, which stay in their place (#364).
  const top = async (part: Locator) => (await part.boundingBox())!.y
  expect(await top(shared)).toBeGreaterThan(await top(sheet.getByRole('region', { name: 'Details' })))

  await shared.getByRole('button', { name: 'Leave them on one port' }).click()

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
  await reconnect(testbed)
  await expect(outlined(page)).toHaveCount(1)
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).radius?.clients).toEqual(['127.0.3.10'])

  await testbed.sim('radius', '127.0.3.10', DESKTOP, '--port', '1')

  await expect(outlined(page)).toHaveCount(0)
  await map(page).getByRole('button', { name: /^desktop / }).click()
  await expect(page.getByRole('dialog', { name: 'desktop' }).getByText('Strong')).toBeVisible()
})

/** A slow cable's speed, on its wire. */
const speedBadge = (page: Page, said: string) => page.getByRole('img', { name: `Runs at ${said}, slower than both ends can` })

test('a cable slower than both its ends can shows its speed on the wire, and the device’s sheet says why, until it is fixed', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('lease', '02:00:00:00:00:06', '--hostname', 'television', '--port', '3')
  await testbed.sim('speed', '3', '100', '--can', '1000')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')

  await expect(speedBadge(page, '100 Mbit/s')).toHaveText('100M')
  await expect(orangeCables(page)).toHaveCount(1)
  await map(page).getByRole('button', { name: /^television / }).click()
  const sheet = page.getByRole('dialog', { name: 'television' })
  const slow = sheet.getByRole('listitem').filter({ hasText: 'Port 3 runs at' })
  await expect(slow).toHaveText('Port 3 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.Try another cable, or another port.')
  await expect(slow.getByRole('button')).toHaveCount(0)

  // Another cable: the port runs at 1 Gbit/s.
  await testbed.sim('speed', '3', '1000', '--can', '1000')

  await expect(slow).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(speedBadge(page, '100 Mbit/s')).toHaveCount(0)
  await expect(orangeCables(page)).toHaveCount(0)
})

test('a slow cable on a reported switch’s port, as the switch tells over MAU-MIB, is shown on its wire and in both sheets', async ({ testbed }) => {
  // The desktop's cable runs at 100 Mbit/s although both ends can do 1 Gbit/s, as the switch tells
  // over MAU-MIB.
  const { page } = await household(testbed, async () => {
    await testbed.sim('speed', '1', '100', '--can', '1000', '--on', HALL_SWITCH)
  })

  await expect(speedBadge(page, '100 Mbit/s')).toHaveText('100M')
  await tap(page, 'hall-switch')
  const why = 'Port 1 runs at 100 Mbit/s, although both ends can do 1 Gbit/s.'
  await expect(page.getByRole('dialog', { name: 'hall-switch' }).getByText(why)).toBeVisible()
  await page.keyboard.press('Escape')
  await map(page).getByRole('button', { name: /^desktop / }).click()
  await expect(page.getByRole('dialog', { name: 'desktop' }).getByText(why)).toBeVisible()
})


test('a switch set up as its steps say has no anomaly for its VLAN settings, and a port set up otherwise has one', async ({ testbed }) => {
  // The owner set the hall switch up by its steps: its uplink, port 8, a trunk with every group VLAN
  // and the Infrastructure VLAN, 99, tagged, and every other port as it came. It tells its VLAN settings over Q-BRIDGE-MIB.
  const { page, hall } = await household(testbed, async () => {
    const { body } = await testbed.get('/api/v1/groups')
    const vlans = (body as { items: { spec: { vlan: number | null } }[] }).items.flatMap((g) => g.spec.vlan ?? [])
    await testbed.sim('vlan', '8', '--on', HALL_SWITCH, '--tagged', [...vlans, 99].join(','))
  })
  const settings = async () =>
    ((await testbed.get('/api/v1/anomalies')).body as { items: { id: string }[] }).items.map((a) => a.id).filter((id) => id.startsWith('vlan_settings'))
  await expect(orangeCables(page)).toHaveCount(1)
  expect(await settings()).toEqual([])

  // Someone puts the desktop's port on VLAN 77 by hand; the router reads the switch again.
  await testbed.sim('vlan', '1', '--on', HALL_SWITCH, '--pvid', '77')
  await readAgain(testbed, hall)

  await expect.poll(settings).toEqual([`vlan_settings:${hall.id}:1`])
  await expect(orangeCables(page)).toHaveCount(2)
  await tap(page, 'hall-switch')
  const card = page.getByRole('dialog', { name: 'hall-switch' }).getByRole('listitem').filter({ hasText: "Port 1 isn't set up as the steps say" })
  await expect(card).toHaveText("Port 1 isn't set up as the steps say: its PVID is 77, not 1.Leave port 1 on the LAN untagged, with MAC authentication (MAB) picking its VLAN.")
  await expect(card.getByRole('button')).toHaveCount(0)
})
