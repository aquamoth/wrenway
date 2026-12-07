// A switch's or an access point's bottom sheet, at phone width, from first boot's Your network step
// (its map). Trust comes first (#170): it needs no check, and makes it Reported. Then every
// hand-setup step it needs, SNMP with the router's own community first, VLANs and RADIUS included,
// shown only once it is trusted (#191), and then the router's check (it reads the switch over SNMP),
// which is ruled out until it is trusted and fails, saying why, until the switch answers only the
// router's community, read-only (#194), its ports are set as its steps say and its management is on
// the Infrastructure VLAN (#199): the check covers every step the router can read back. Trust and
// Check settings sit side by side at the foot of the sheet and never move, each showing its own
// state. Its name is edited in place, and the Black hole works through its access group, which the
// simulator is handed from Activate on. Nothing is adoptable in this build.
import type { Locator, Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const SWITCH = '02:00:00:00:00:21'

/** A signed-in phone on the Your network step, once the hall switch was heard there. */
async function heard(testbed: Testbed): Promise<Page> {
  await testbed.answering('switch', '127.0.3.10', SWITCH, 'hall-switch', 'Example GS-8')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(row(page, /hall-switch/)).toBeVisible()
  return page
}

const button = (page: Page, name: string | RegExp) => page.getByRole('button', { name, exact: typeof name === 'string' })
/** A switch or an access point on the step's map. */
const row = (page: Page, name: RegExp) => page.getByRole('list', { name: 'Network' }).getByRole('button', { name })
/** The green tick the map puts on one trusted. */
const ticked = (item: Locator) => item.getByRole('img', { name: 'Trusted' })

/** Who the simulator was last handed in the setup group, and who is black-holed. */
async function inSetup(testbed: Testbed) {
  const { reachability } = JSON.parse(await testbed.sim('show')) as {
    reachability: { groups: { id: string; devices: string[] }[]; black_hole: string[] }
  }
  return { setup: reachability.groups.find((g) => g.id === 'setup')?.devices, black_hole: reachability.black_hole }
}

/** Whether the simulator was last handed the switch in the setup group, who in the Infrastructure network, and who its
 *  DHCP server serves from the Infrastructure network's subnet. */
async function inNetwork(testbed: Testbed) {
  const { reachability, dhcp } = JSON.parse(await testbed.sim('show')) as {
    reachability: { groups: { id: string; devices: string[] }[] }
    dhcp: { groups: { id: string; devices: string[] }[] }
  }
  const of = (groups: { id: string; devices: string[] }[], id: string) => groups.find((g) => g.id === id)?.devices
  return { inSetup: !!of(reachability.groups, 'setup')?.includes(SWITCH), infrastructure: of(reachability.groups, 'infrastructure'), served: of(dhcp.groups, 'infrastructure') }
}

/** The switch as the appliance has it. */
async function hallSwitch(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/infrastructure')
  return (body as { items: { id: string; spec: { name: string; black_hole: boolean; trusted: boolean } }[] }).items[0]
}

/** Where `control` sits on the page, once nothing slides any more. */
const place = async (control: Locator) => {
  await control.page().waitForFunction(() => document.getAnimations().length === 0)
  const box = await control.boundingBox()
  return box && { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(box.width) }
}

test('a found switch is trusted with no check first, then its hand-setup steps, then Check settings confirms them, with both buttons in their places throughout', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await expect(row(page, /hall-switch/)).toHaveAccessibleName('hall-switch Untrusted')

  await row(page, /hall-switch/).click()

  const sheet = page.getByRole('dialog')
  const steps = sheet.getByRole('list', { name: 'Hand-setup steps' }).getByRole('listitem')
  // Not trusted yet, it has no hand-setup steps (#191): the last moves its management onto VLAN 99,
  // which its way up carries only once it is trusted. The appliance offers none either.
  await expect(sheet).toContainText('Trust it first: its hand-setup steps follow.')
  await expect(steps).toHaveCount(0)
  await expect(sheet.getByRole('button', { name: 'Copy secret' })).toHaveCount(0)
  await expect(sheet.getByRole('button', { name: 'Copy community' })).toHaveCount(0)
  expect(((await testbed.get('/api/v1/infrastructure')).body as { items: { status: { hand_setup: unknown } }[] }).items[0].status.hand_setup).toBeNull()
  await expect(sheet.getByText('127.0.3.10')).toBeVisible()
  await expect(sheet.getByText('Example GS-8')).toBeVisible()
  // Beside its name, the map's disc: the known model's picture, greyed until it is trusted (#176).
  const disc = sheet.getByRole('img', { name: 'Switch, not trusted yet' })
  await expect(disc).toHaveCSS('filter', 'grayscale(1)')
  await expect(disc).toHaveCSS('opacity', '0.4')
  const trust = button(page, 'Trust')
  const check = button(page, 'Check settings')
  // Check settings is ruled out until it is trusted, in the appliance's words, which refuses it too.
  const notTrusted = '"hall-switch" isn\'t trusted yet: trust it first, then check its settings.'
  await expect(check).toHaveAttribute('title', notTrusted)
  const { id } = await hallSwitch(testbed)
  const refused = await testbed.request('POST', `/api/v1/infrastructure/${id}/check`)
  expect([refused.status, (refused.body as { message: string }).message]).toEqual([422, notTrusted])
  const trustAt = await place(trust)
  const checkAt = await place(check)

  await trust.click()

  // Trust turns into a greyed Trusted ✓ in place, and Check settings opens up beside it.
  const trusted = button(page, 'Trusted ✓')
  await expect(trusted).toBeDisabled()
  // Trusted, its disc gets its colour back.
  await expect(sheet.getByRole('img', { name: 'Switch', exact: true })).toHaveCSS('filter', 'none')
  await expect(ticked(row(page, /hall-switch/))).toBeVisible()
  expect((await hallSwitch(testbed)).spec.trusted).toBe(true)
  await expect(check).not.toHaveAttribute('title')
  expect([await place(trusted), await place(check)]).toEqual([trustAt, checkAt])
  // Trusted, its steps show between the two, by role once the router has read its ports: SNMP first,
  // with the router's own community, then the RADIUS server with its secret (both with the copy icon,
  // as the Wi-Fi password has), conditional on MAB for a model not known either way (#193), and the
  // management VLAN last.
  await expect(sheet).not.toContainText('Trust it first')
  await expect(steps.first()).toHaveText(/^Turn off the SNMP community public\. Turn on SNMP v2c, read-only, with this community:[a-z2-9]{16}$/)
  await expect(steps.filter({ hasText: /^If it supports MAB, the RADIUS server: [\d.]+, port 1812, with this secret:[a-z0-9]{24}$/ })).toHaveCount(1)
  await expect(sheet.getByRole('button', { name: 'Copy secret' })).toBeVisible()
  await expect(sheet.getByRole('button', { name: 'Copy community' })).toBeVisible()
  await expect(steps.last()).toHaveText(/^Management VLAN: 99, the Infrastructure network \(192\.168\.\d{1,3}\.0\/24\)\. Leave the switch's address on DHCP \(recommended\): the router hands it one there and keeps track of it\. A fixed address in that subnet works too\. Set this last: the switch moves off the LAN\.$/)
  // It has no access group to offer: trusted, it is in the Infrastructure network, served from its subnet.
  await expect(sheet.getByRole('radio')).toHaveCount(0)
  await expect.poll(() => inNetwork(testbed)).toEqual({ inSetup: false, infrastructure: [SWITCH], served: [SWITCH] })

  // Set up as it came, it answers public, read-write: the check fails, says why in a word on its
  // button, and in full, with what to do, in the notification bar.
  await check.click()

  const failed = button(page, 'Check again · public on')
  await expect(failed).toBeVisible()
  await expect(page.getByRole('alert')).toHaveText(
    "It answers the SNMP community public, which can change its settings, not the router's. Set the router's community, read-only, as the steps say, and turn public off.",
  )
  expect([await place(trusted), await place(failed)]).toEqual([trustAt, checkAt])
  // Its SNMP set up as the steps say, but its management still on the LAN untagged: the check covers
  // every step the router can read back (#199), so it fails on the last one, naming its VLAN.
  await testbed.setUpByHand(id, { management: false })

  await failed.click()

  const untagged = button(page, 'Check again · VLAN 99')
  await expect(untagged).toBeVisible()
  await expect(page.getByRole('alert')).toHaveText(
    'Its management is on the LAN untagged, not on the Infrastructure VLAN (99). Set its management VLAN to 99, as its last step says.',
  )
  // Its sheet shows the same as a fault, with the step that fixes it, until the router hears it on VLAN 99.
  const fault = sheet.getByRole('listitem').filter({ hasText: 'Its management is on the LAN untagged' })
  await expect(fault).toHaveText('Its management is on the LAN untagged, not on the Infrastructure VLAN (99).Set its management VLAN to 99, as its last step says.')
  await testbed.moveManagement(id, 99)

  await expect(fault).toHaveCount(0)
  await untagged.click()

  const ok = button(page, 'Settings OK ✓')
  await expect(ok).toBeVisible()
  expect([await place(trusted), await place(ok)]).toEqual([trustAt, checkAt])
  // Confirmed, its steps fold into a row of their own.
  await expect(steps).toHaveCount(0)
  await sheet.getByRole('button', { name: 'Hand-setup steps' }).click()
  await expect(page.getByRole('dialog', { name: 'Hand-setup steps' }).getByRole('listitem').last()).toHaveText(/^Management VLAN: 99, the Infrastructure network \(192\.168\.\d{1,3}\.0\/24\)\. Leave the switch's address on DHCP \(recommended\): the router hands it one there and keeps track of it\. A fixed address in that subnet works too\. Set this last: the switch moves off the LAN\.$/)
})

test('a check fails while a port differs from the steps, naming it, and passes once it is set as they say', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await row(page, /hall-switch/).click()
  await button(page, 'Trust').click()
  await expect(button(page, 'Trusted ✓')).toBeVisible()
  const { id } = await hallSwitch(testbed)
  const { body } = await testbed.get(`/api/v1/infrastructure/${id}`)
  const { vlans } = (body as { status: { hand_setup: { vlans: number[] } } }).status.hand_setup
  // Its SNMP and its management set up as the steps say, but its uplink, port 8, left as it came:
  // the LAN alone, which the switch tells over Q-BRIDGE-MIB (#199).
  await testbed.setUpByHand(id)
  await testbed.sim('vlan', '8', '--on', SWITCH)

  await button(page, 'Check settings').click()

  const failed = button(page, 'Check again · port 8')
  await expect(failed).toBeVisible()
  await expect(page.getByRole('alert')).toHaveText(
    `Port 8 isn't set up as the steps say: VLANs ${vlans.slice(0, -1).join(', ')} and ${vlans.at(-1)} aren't tagged on it. Make port 8 a trunk: the LAN untagged, every group VLAN and the Infrastructure VLAN tagged.`,
  )
  // Set as its steps say, it passes at once: the check reads the switch's ports afresh.
  await testbed.sim('vlan', '8', '--on', SWITCH, '--tagged', vlans.join(','))

  await failed.click()

  await expect(button(page, 'Settings OK ✓')).toBeVisible()
})

test('a check that gets no answer says so in its own button, and passes once the switch answers again', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await row(page, /hall-switch/).click()
  await button(page, 'Trust').click()
  await expect(button(page, 'Trusted ✓')).toBeVisible()
  // A fresh simulator answers for nothing: the switch is as good as unplugged.
  await testbed.restartSimulator()

  await button(page, 'Check settings').click()

  await expect(button(page, 'Check again · no answer')).toBeVisible()
  await expect(button(page, 'Trusted ✓')).toBeVisible()
  await testbed.answering('switch', '127.0.3.10', SWITCH, 'hall-switch', 'Example GS-8')
  await testbed.setUpByHand((await hallSwitch(testbed)).id)
  await button(page, 'Check again · no answer').click()
  await expect(button(page, 'Settings OK ✓')).toBeVisible()
})

test('a switch is named in place, sent to the Black hole and taken out again, and stays in the setup group until Activate', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await row(page, /hall-switch/).click()
  const sheet = page.getByRole('dialog')

  const name = sheet.getByRole('textbox', { name: 'Name' })
  await expect(name).toHaveValue('hall-switch')
  await name.fill('Hall switch')
  await name.press('Enter')
  await expect(row(page, /Hall switch/)).toBeVisible()
  // Before Activate one nobody trusted is in the setup group at the HAL: the router reads it all the same.
  expect(await inSetup(testbed)).toEqual({ setup: [SWITCH], black_hole: [] })

  await button(page, 'Move to the Black hole').click()

  await expect(sheet.getByText('In the Black hole.')).toBeVisible()
  await expect(row(page, /Hall switch/)).toContainText('Black hole')
  expect((await hallSwitch(testbed)).spec.black_hole).toBe(true)
  expect(await inSetup(testbed)).toEqual({ setup: [SWITCH], black_hole: [] })

  await button(page, 'Take it out of the Black hole').click()
  await expect(row(page, /Hall switch/)).toHaveAccessibleName('Hall switch Untrusted')
  expect((await hallSwitch(testbed)).spec.black_hole).toBe(false)
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /Hall switch/)).toContainText('Black hole')
})

test('names, trust and the Black hole survive a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  const page = await heard(testbed)
  await row(page, /attic-ap/).click()
  await page.getByRole('dialog').getByRole('textbox', { name: 'Name' }).fill('Attic')
  await button(page, 'Trust').click()
  await expect(button(page, 'Trusted ✓')).toBeVisible()
  // Trusted, an access point's own rule for its port and its Wi-Fi.
  await expect(page.getByRole('dialog').getByRole('list', { name: 'Hand-setup steps' })).toContainText('Wi-Fi: a VLAN per client from RADIUS')
  await page.keyboard.press('Escape')
  await expect(ticked(row(page, /Attic/))).toBeVisible()
  await row(page, /hall-switch/).click()
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /hall-switch/)).toContainText('Black hole')

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await expect(ticked(row(page, /Attic/))).toBeVisible()
  await expect(row(page, /hall-switch/)).toContainText('Black hole')
  // From Activate on it is black-holed at the HAL.
  await testbed.activate()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability.black_hole).toEqual([SWITCH])
})

test('an access point behind a switch nobody trusted yet hangs behind it on the map, and its Trust waits for the switch (#175)', async ({ testbed }) => {
  await testbed.start()
  // The office switch on the router's port 4, the living room access point on its port 1.
  await testbed.sim('snmp', 'switch', '127.0.3.10', SWITCH, '--name', 'office-switch', '--model', 'Example GS-8', '--port', '4')
  await testbed.sim('snmp', 'access-point', '127.0.3.11', '02:00:00:00:00:22', '--name', 'living-room-ap', '--model', 'Example AP-2', '--on', SWITCH, '--port', '1')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const office = await testbed.found('office-switch')
  const ap = await testbed.found('living-room-ap')
  // The router reads the switch nobody trusted yet too, to place what is behind it.
  await expect
    .poll(async () => ((await testbed.get('/api/v1/links')).body as { items: { status: { ends: { item: string; port: number | null }[] } }[] }).items.map((l) => l.status.ends.map((e) => e.item)))
    .toEqual([
      ['appliance', office.id],
      [office.id, ap.id],
    ])
  await expect(row(page, /office-switch/)).toHaveAccessibleName('office-switch Untrusted')
  await expect(row(page, /living-room-ap/)).toHaveAccessibleName('living-room-ap Untrusted')

  // The access point's Trust waits for the switch, and the router refuses it too.
  await row(page, /living-room-ap/).click()
  const waits = button(page, 'Trust office-switch first')
  await expect(waits).toBeDisabled()
  const refused = await testbed.request('PATCH', `/api/v1/infrastructure/${ap.id}`, { spec: { trusted: true } })
  expect([refused.status, (refused.body as { code: string; message: string }).code]).toEqual([422, 'behind_untrusted'])
  expect((refused.body as { message: string }).message).toBe('"living-room-ap" is behind "office-switch", which isn\'t trusted yet: trust "office-switch" first.')
  await page.keyboard.press('Escape')

  // Trusted, the switch gets its colour back and its tick, and the access point's Trust opens up.
  await row(page, /office-switch/).click()
  await button(page, 'Trust').click()
  await expect(button(page, 'Trusted ✓')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(ticked(row(page, /office-switch/))).toBeVisible()
  await row(page, /living-room-ap/).click()
  await button(page, 'Trust').click()
  await expect(button(page, 'Trusted ✓')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(ticked(row(page, /living-room-ap/))).toBeVisible()
})
