// The Black hole cuts off a switch or an access point and everything through it (#180), at phone
// width. The router can't trust one it put there to pass traffic, so: alone on one of the box's ports,
// that port carries nothing; behind a reported switch, everything that switch learned on its port to
// it is dropped, and the switch shows an anomaly with the step to disable that port, which clears once
// the port is down. Either way the map keeps the branch where it was, greyed, its devices with their
// own groups, and out of the Black hole they are back in them. Moving one in is a risky change, which
// reverts by itself unless a page confirms it in time (#181); and one held where it was that is heard
// somewhere else moves there, once, as does anything behind it (#181). What is cut off in each case is the
// wiring's unit tests' (crates/core/src/wiring.rs), the port that carries nothing the behaviour
// suite's (crates/behaviour/tests/behaviour/black_hole.rs).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const LAPTOP = '02:00:00:00:00:02'
const PHONE = '02:00:00:00:00:05'
const HALL_SWITCH = '02:00:00:00:00:21'
const ATTIC_AP = '02:00:00:00:00:22'

const map = (page: Page) => page.getByRole('list', { name: 'Network' })
/** The item of the map whose control is named `name`. */
const item = (page: Page, name: string | RegExp) => map(page).getByRole('listitem').filter({ has: page.getByRole('button', { name, exact: true }) })
/** Whether an item of the map is drawn greyed (`GREYED` in src/pages/network/art.tsx). */
const greyed = (place: ReturnType<typeof item>) => place.locator('g[style*="grayscale"]')

type Reachability = { groups: { id: string; devices: string[] }[]; black_hole: string[]; black_hole_ports: number[] }
/** The reachability area the simulator was handed last. */
const reachability = async (testbed: Testbed) => JSON.parse(await testbed.sim('show')).reachability as Reachability
const inHome = async (testbed: Testbed) => (await reachability(testbed)).groups.find((g) => g.id === 'home')!.devices

/**
 * Whether the router has read the switch or access point `id` over SNMP: it lists its ports. A
 * trusted one not set up yet is asked with the router's community first, which it doesn't answer,
 * so its first reading takes a second longer.
 */
async function read(testbed: Testbed, id: string) {
  return (((await testbed.get(`/api/v1/infrastructure/${id}`)).body as { status: { ports: unknown[] } }).status.ports.length > 0)
}

/** Moves the device with this hardware address to `group`, as its sheet does, once the core lists it. */
async function moveTo(testbed: Testbed, hardwareAddress: string, group: string) {
  type Device = { id: string; status: { hardware_addresses: string[] } }
  const listed = async () => ((await testbed.get('/api/v1/devices')).body as { items: Device[] }).items.find((d) => d.status.hardware_addresses.includes(hardwareAddress))
  await expect.poll(listed).toBeTruthy()
  expect((await testbed.request('PATCH', `/api/v1/devices/${(await listed())!.id}`, { spec: { group } })).status).toBe(200)
}

/** A signed-in phone on the Network tab, every device drawn. */
async function networkTab(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await expect(page.getByRole('heading', { name: 'Network', level: 1 })).toBeVisible()
  return page
}

test('a switch in the Black hole alone on a box port has the port carry nothing, stays on the map greyed with its devices, and out of it they are back in their groups', async ({ testbed }) => {
  // The hall switch, trusted by cable (#203), on the box's port 3, the laptop on its port 2, in Home.
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.activate()
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--on', HALL_SWITCH, '--port', '2')
  await moveTo(testbed, LAPTOP, 'home')
  const hall = await testbed.found('hall-switch')
  const page = await networkTab(testbed)
  const laptop = item(page, 'laptop Home')
  await expect(laptop).toBeVisible()
  await expect(greyed(laptop)).toHaveCount(0)

  // A tap selects the hall switch, and another opens its sheet.
  const hallSwitch = item(page, 'hall-switch').getByRole('button')
  await hallSwitch.click()
  await expect(hallSwitch).toHaveAttribute('aria-current', 'true')
  await hallSwitch.click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await sheet.getByRole('button', { name: 'Move to the Black hole' }).click()
  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('SetupBlack hole')
  // A risky change (#181): the page reaches the appliance still, so it confirms it by itself.
  await expect(page.getByRole('status').filter({ hasText: 'Confirmed' })).toHaveText('✅ Confirmed: Moved switch "hall-switch" to Black hole')
  await page.keyboard.press('Escape')

  // Port 3 carries nothing, and the laptop is black-holed, though it keeps its group.
  await expect.poll(async () => (await reachability(testbed)).black_hole_ports).toEqual([3])
  expect((await reachability(testbed)).black_hole).toEqual(expect.arrayContaining([HALL_SWITCH, LAPTOP]))
  expect(await inHome(testbed)).not.toContain(LAPTOP)
  type Device = { spec: { group: string }; status: { hardware_addresses: string[] } }
  const devices = ((await testbed.get('/api/v1/devices')).body as { items: Device[] }).items
  expect(devices.find((d) => d.status.hardware_addresses.includes(LAPTOP))?.spec.group).toBe('home')
  // The map keeps the switch on port 3 and the laptop behind it, both greyed.
  const holed = item(page, 'hall-switch Black hole')
  await expect(greyed(holed)).toHaveCount(1)
  await expect(holed).toContainText('Black hole')
  await expect(greyed(laptop)).toHaveCount(1)
  await expect(laptop).toContainText('Home')

  // The Black hole's filter hides what it cuts off with it.
  await page.getByRole('button', { name: /^Filters/ }).click()
  const filters = page.getByRole('dialog', { name: 'Filters' })
  await filters.getByRole('switch', { name: 'Black hole' }).click()
  await expect(holed).toHaveCount(0)
  await expect(laptop).toHaveCount(0)
  await filters.getByRole('switch', { name: 'Black hole' }).click()
  await page.keyboard.press('Escape')
  await expect(laptop).toBeVisible()

  // Out of the Black hole, the port carries again and the laptop is back in Home.
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${hall.id}`, { spec: { black_hole: false } })).status).toBe(200)
  await expect.poll(async () => (await reachability(testbed)).black_hole_ports).toEqual([])
  expect(await inHome(testbed)).toContain(LAPTOP)
  expect((await reachability(testbed)).black_hole).toEqual([])
  await expect(greyed(laptop)).toHaveCount(0)
})

test('an access point in the Black hole behind a trusted switch has what the switch learned on its port dropped, and the switch shows the step to disable that port until it is down', async ({ testbed }) => {
  // The hall switch, trusted by cable (#203), on the box's port 3; the attic access point on its port
  // 4, the phone on the access point's Wi-Fi, in Home.
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.sim('snmp', 'access-point', '127.0.3.11', ATTIC_AP, '--name', 'attic-ap', '--model', 'Example AP-2', '--on', HALL_SWITCH, '--port', '4')
  await testbed.activate()
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--on', ATTIC_AP)
  await moveTo(testbed, PHONE, 'home')
  const hall = await testbed.found('hall-switch')
  const attic = await testbed.found('attic-ap')
  await testbed.setUpByHand(hall.id)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${hall.id}/check`)).status).toBe(200)
  type Link = { status: { ends: { item: string; port: number | null }[] } }
  const way = async () => ((await testbed.get('/api/v1/links')).body as { items: Link[] }).items.find((l) => l.status.ends[1].item === attic.id)?.status.ends[0]
  await expect.poll(way).toEqual({ item: hall.id, port: 4 })
  // The router has read the access point, so what it told is held once it is in the Black hole.
  await expect.poll(() => read(testbed, attic.id)).toBe(true)
  const page = await networkTab(testbed)

  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${attic.id}`, { spec: { black_hole: true } })).status).toBe(200)

  // Everything the hall switch learned on its port 4 is dropped; the box's port 3 carries the switch.
  await expect.poll(async () => (await reachability(testbed)).black_hole).toEqual(expect.arrayContaining([ATTIC_AP, PHONE]))
  expect((await reachability(testbed)).black_hole_ports).toEqual([])
  expect(await inHome(testbed)).not.toContain(PHONE)
  // The hall switch's sheet has the step, as an anomaly, and in its hand-setup steps.
  const why = 'Port 4 leads to an access point in the Black hole, and its link is up.'
  // A tap selects the hall switch, and another opens its sheet.
  const hallSwitch = item(page, 'hall-switch').getByRole('button')
  await hallSwitch.click()
  await expect(hallSwitch).toHaveAttribute('aria-current', 'true')
  await hallSwitch.click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await expect(sheet.getByRole('listitem').filter({ hasText: why })).toHaveText(`${why}Disable port 4.`)
  await sheet.getByRole('button', { name: 'Hand-setup steps' }).click()
  await expect(page.getByRole('dialog', { name: 'Hand-setup steps' }).getByRole('listitem').filter({ hasText: 'Port 4: disabled.' })).toBeVisible()
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')
  await expect(greyed(item(page, 'attic-ap Black hole'))).toHaveCount(1)
  await expect(greyed(item(page, 'phone Home'))).toHaveCount(1)

  // The owner disables port 4: once the router reads the switch again, the anomaly clears, and the
  // access point and the phone stay where they were.
  await testbed.sim('speed', '4', '--on', HALL_SWITCH)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${hall.id}/check`)).status).toBe(200)
  type Anomaly = { id: string }
  const anomalies = async () => ((await testbed.get('/api/v1/anomalies')).body as { items: Anomaly[] }).items.map((a) => a.id)
  await expect.poll(anomalies).not.toContain(`black_hole_link:${hall.id}:4`)
  expect(await way()).toEqual({ item: hall.id, port: 4 })
  expect((await reachability(testbed)).black_hole).toEqual(expect.arrayContaining([ATTIC_AP, PHONE]))

  // Out of the Black hole, the phone is back in Home.
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${attic.id}`, { spec: { black_hole: false } })).status).toBe(200)
  await expect.poll(() => inHome(testbed)).toContain(PHONE)
  expect((await reachability(testbed)).black_hole).toEqual([])
})

/**
 * The hall switch, trusted, on the box's port 3; the attic access point on its port 4, in the Black
 * hole, the port to it disabled, so the router holds the link it last had; the phone on the access
 * point's Wi-Fi, in Home, cut off. Answers the hall switch's and the access point's ids.
 */
async function anAccessPointHeldInTheBlackHole(testbed: Testbed) {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.sim('snmp', 'access-point', '127.0.3.11', ATTIC_AP, '--name', 'attic-ap', '--model', 'Example AP-2', '--on', HALL_SWITCH, '--port', '4')
  await testbed.activate()
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--on', ATTIC_AP)
  await moveTo(testbed, PHONE, 'home')
  const hall = await testbed.found('hall-switch')
  const attic = await testbed.found('attic-ap')
  await testbed.setUpByHand(hall.id)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${hall.id}/check`)).status).toBe(200)
  await expect.poll(() => wayTo(testbed, attic.id)).toEqual([{ item: hall.id, port: 4 }])
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${attic.id}`, { spec: { black_hole: true } })).status).toBe(200)
  await confirm(testbed)
  await expect.poll(async () => (await reachability(testbed)).black_hole).toEqual(expect.arrayContaining([ATTIC_AP, PHONE]))
  await testbed.sim('speed', '4', '--on', HALL_SWITCH)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${hall.id}/check`)).status).toBe(200)
  expect(await wayTo(testbed, attic.id)).toEqual([{ item: hall.id, port: 4 }])
  return { hall, attic }
}

type End = { item: string; port: number | null }
/** The nearer end of every link to the item `id`: where the router places it. */
const wayTo = async (testbed: Testbed, id: string) => {
  type Link = { status: { ends: End[] } }
  return ((await testbed.get('/api/v1/links')).body as { items: Link[] }).items.filter((l) => l.status.ends[1].item === id).map((l) => l.status.ends[0])
}
/** Where the router places the device with this hardware address: its attachment point. */
const attachedAt = async (testbed: Testbed, hardwareAddress: string) => {
  type Device = { status: { hardware_addresses: string[]; attachment_point: End | null } }
  const devices = ((await testbed.get('/api/v1/devices')).body as { items: Device[] }).items
  return devices.filter((d) => d.status.hardware_addresses.includes(hardwareAddress)).map((d) => d.status.attachment_point)
}
/** Confirms the confirm window, while one is open, as a page that reaches the appliance does. */
async function confirm(testbed: Testbed) {
  const { status, body } = await testbed.get('/api/v1/changesets/pending')
  if (status !== 200) return
  const { id } = body as { id: string }
  expect((await testbed.request('POST', '/api/v1/changesets/pending/confirm', { id })).status).toBe(204)
}

test('a switch or an access point held in the Black hole that is plugged in elsewhere moves there on the map, once, and so does a device from behind it (#181)', async ({ testbed }) => {
  const { attic } = await anAccessPointHeldInTheBlackHole(testbed)
  const page = await networkTab(testbed)
  await expect(item(page, 'attic-ap Black hole')).toHaveCount(1)

  // The phone turns up on the box's port 2: it is there, once, and no longer cut off.
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--port', '2')
  await expect.poll(() => attachedAt(testbed, PHONE)).toEqual([{ item: 'appliance', port: 2 }])
  await expect.poll(() => inHome(testbed)).toContain(PHONE)
  await expect(item(page, 'phone Home')).toHaveCount(1)
  await expect(greyed(item(page, 'phone Home'))).toHaveCount(0)

  // The access point is unplugged and plugged into the box's port 4: it hangs there, once.
  await testbed.sim('leave', ATTIC_AP)
  await testbed.sim('snmp', 'access-point', '127.0.3.11', ATTIC_AP, '--name', 'attic-ap', '--model', 'Example AP-2', '--port', '4')
  await expect.poll(() => wayTo(testbed, attic.id)).toEqual([{ item: 'appliance', port: 4 }])
  await expect.poll(async () => (await reachability(testbed)).black_hole_ports).toEqual([4])
  await expect(item(page, 'attic-ap Black hole')).toHaveCount(1)
  await expect(item(page, 'phone Home')).toHaveCount(1)
})

test('moving a switch into the Black hole is a risky change: with no page to confirm it, it reverts by itself at the deadline (#181)', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.activate()
  const hall = await testbed.found('hall-switch')

  // Its preview says so.
  const operations = [{ op: 'update_infrastructure', id: hall.id, spec: { black_hole: true } }]
  type Preview = { status: { risky: boolean; warnings: { code: string }[] } }
  const { body } = await testbed.request('POST', '/api/v1/changesets/preview', { spec: { operations } })
  expect((body as Preview).status.risky).toBe(true)
  expect((body as Preview).status.warnings.map((w) => w.code)).toEqual(['black_hole_infrastructure'])

  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${hall.id}`, { spec: { black_hole: true } })).status).toBe(200)
  const pending = await testbed.get('/api/v1/changesets/pending')
  expect(pending.status).toBe(200)
  await expect.poll(async () => (await reachability(testbed)).black_hole_ports).toEqual([3])

  // Nobody confirms: the simulator's clock reaches the deadline, and it is out again.
  await testbed.sim('clock', (pending.body as { status: { deadline: string } }).status.deadline)
  await expect.poll(async () => (await reachability(testbed)).black_hole_ports).toEqual([])
  type Item = { spec: { black_hole: boolean } }
  expect(((await testbed.get(`/api/v1/infrastructure/${hall.id}`)).body as Item).spec.black_hole).toBe(false)
  expect((await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
})
