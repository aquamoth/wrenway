// A switch's or an access point's bottom sheet, at phone width, from first boot's Your network step
// (its map). One reached by cable is trusted from the moment the router finds it (#203): Reported, in
// the Infrastructure network, and set up by hand, as this build adopts nothing: Set up by hand, at the
// foot of its sheet, opens every hand-setup step it needs in a sheet of their own (#364), SNMP with the
// router's own community first, VLANs and RADIUS included, and then the router's check (it reads the
// switch over SNMP), which fails, saying why, until the switch answers only the router's community,
// read-only (#194), its ports are set as its steps say and its management is on the Infrastructure VLAN
// (#199): the check covers every step the router can read back. Open settings, its own settings page
// in a new tab, and Check settings sit side by side at the foot of the steps and never move, each
// showing its own state. One reached over Wi-Fi, an extender, waits for the owner's Trust instead
// (#170), and trust goes outward (#175). Every address shown has a
// copy icon after it. Its name is edited in place, and the Black hole works through its access group,
// which the simulator is handed from Activate on.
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
/** The sheet with an item's hand-setup steps, over its own. */
const handSetup = (page: Page) => page.getByRole('dialog', { name: 'Hand-setup steps' })
/** The actions at the foot of a sheet that are for one state or another. */
const foot = (sheet: Locator) => sheet.getByRole('button', { name: /^(Trust.*|Adopt|Un-adopt|Set up by hand|Hand-setup steps|Check settings|Move to the Black hole|Untrust|Take it out of the Black hole)$/ })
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

/** Where `control` sits on the page, once it is in view and nothing slides any more. */
const place = async (control: Locator) => {
  await expect(control).toBeInViewport()
  await control.page().waitForFunction(() => document.getAnimations().length === 0)
  const box = await control.boundingBox()
  return box && { x: Math.round(box.x), y: Math.round(box.y), width: Math.round(box.width) }
}

/** What the clipboard holds once `copy` was pressed. Needs the clipboard permissions. */
async function copied(copy: Locator): Promise<string> {
  await copy.click()
  return copy.page().evaluate(() => navigator.clipboard.readText())
}

test('a switch found by cable is trusted at once and set up by hand: its steps in a sheet of their own, with Open settings and Check settings in their places throughout (#203, #364)', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: testbed.url })
  // Trusted by cable, it has its colour on the map, and no tick: nobody had to trust it.
  await expect(row(page, /hall-switch/)).toHaveAccessibleName('hall-switch')
  await expect(ticked(row(page, /hall-switch/))).toHaveCount(0)
  const { id } = await hallSwitch(testbed)
  expect((await hallSwitch(testbed)).spec.trusted).toBe(true)
  // Served from the Infrastructure network's subnet from the moment it is found, before Activate
  // too, so its address never changes at a Trust (#201).
  await expect.poll(() => inNetwork(testbed)).toEqual({ inSetup: false, infrastructure: [SWITCH], served: [SWITCH] })

  await row(page, /hall-switch/).click()

  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  const steps = handSetup(page).getByRole('list', { name: 'Hand-setup steps' }).getByRole('listitem')
  // Beside its name, the map's disc in its colour; a model the router can't adopt is set up by hand, and
  // nothing says a word of adopting it.
  await expect(sheet.getByRole('img', { name: 'Switch', exact: true })).toHaveCSS('filter', 'none')
  await expect(foot(sheet)).toHaveText(['Set up by hand', 'Move to the Black hole', 'Untrust'])
  await expect(sheet).not.toContainText(/adopt/i)
  // Its address, which opens its settings page, with the copy icon after it, which copies the bare address.
  const details = sheet.getByRole('region', { name: 'Details' })
  await expect(details).toContainText('SetupNot checked')
  await expect(details.getByRole('link', { name: '127.0.3.10' })).toHaveAttribute('href', 'http://127.0.3.10')
  await expect(details).toContainText('127.0.3.10')
  expect(await copied(details.getByRole('button', { name: 'Copy address' }))).toBe('127.0.3.10')
  await expect(details.getByText('Example GS-8')).toBeVisible()
  await button(page, 'Set up by hand').click()
  await expect(handSetup(page)).toContainText("Set these on hall-switch's own settings page.")
  // Open settings opens its own settings page, at its address, in a new tab.
  const open = page.getByRole('link', { name: 'Open settings' })
  await expect(open).toHaveAttribute('href', 'http://127.0.3.10')
  await expect(open).toHaveAttribute('target', '_blank')
  const check = button(page, 'Check settings')
  await expect(check).not.toHaveAttribute('title')
  const openAt = await place(open)
  const checkAt = await place(check)
  // Its steps at once, by role once the router has read its ports: SNMP first, with the router's own
  // community, then the RADIUS server at its address with its secret (each with the copy icon, as the
  // Wi-Fi password has), conditional on MAB for a model not known either way (#193), and the
  // management VLAN last, its subnet with the copy icon too.
  await expect(steps.first()).toHaveText(/^Turn off the SNMP community public\. Turn on SNMP v2c, read-only, with this community:[a-z2-9]{16}$/)
  const radius = steps.filter({ hasText: /^If it supports MAB, the RADIUS server: [\d.]+, port 1812, with this secret:[a-z0-9]{24}$/ })
  await expect(radius).toHaveCount(1)
  expect(await copied(radius.getByRole('button', { name: 'Copy address' }))).toMatch(/^\d+\.\d+\.\d+\.\d+$/)
  await expect(handSetup(page).getByRole('button', { name: 'Copy secret' })).toBeVisible()
  await expect(handSetup(page).getByRole('button', { name: 'Copy community' })).toBeVisible()
  await expect(steps.last()).toHaveText(/^Management VLAN: 99, the Infrastructure network \(192\.168\.\d{1,3}\.0\/24\)\. Leave the switch's address on DHCP \(recommended\): the router hands it one there and keeps track of it\. A fixed address in that subnet works too\. Set this last: the switch moves off the LAN\.$/)
  expect(await copied(steps.last().getByRole('button', { name: 'Copy subnet' }))).toMatch(/^192\.168\.\d{1,3}\.0\/24$/)
  // It has no access group to offer: trusted, it is in the Infrastructure network.
  await expect(sheet.getByRole('radio')).toHaveCount(0)

  // As it came from the factory, it answers public, read-write: the check fails, says why in a word
  // on its button, and in full, with what to do, in the notification bar.
  await check.click()

  const failed = button(page, 'Check again · public on')
  await expect(failed).toBeVisible()
  await expect(page.getByRole('alert')).toHaveText(
    "It answers the SNMP community public, which can change its settings, not the router's. Set the router's community, read-only, as the steps say, and turn public off.",
  )
  expect([await place(open), await place(failed)]).toEqual([openAt, checkAt])
  // Its SNMP set up as the steps say, but its management still on the LAN untagged: the check covers
  // every step the router can read back (#199), so it fails on the last one, naming its VLAN.
  await testbed.setUpByHand(id, { management: false })

  await failed.click()

  const untagged = button(page, 'Check again · VLAN 99')
  await expect(untagged).toBeVisible()
  await expect(page.getByRole('alert')).toHaveText(
    'Its management is on the LAN untagged, not on the Infrastructure VLAN (99). Set its management VLAN to 99, as its last step says.',
  )
  // Over its steps, and in its own sheet, the same is a fault, with the step that fixes it, until the router hears it on VLAN 99.
  await expect(sheet.getByRole('listitem').filter({ hasText: 'Its management is on the LAN untagged' })).toHaveCount(1)
  const fault = handSetup(page).getByRole('listitem').filter({ hasText: 'Its management is on the LAN untagged' })
  await expect(fault).toHaveText('Its management is on the LAN untagged, not on the Infrastructure VLAN (99).Set its management VLAN to 99, as its last step says.')
  await testbed.moveManagement(id, 99)

  await expect(fault).toHaveCount(0)
  await untagged.click()

  const ok = button(page, 'Settings OK ✓')
  await expect(ok).toBeVisible()
  expect([await place(open), await place(ok)]).toEqual([openAt, checkAt])
  // Confirmed, its sheet says it is set up by hand, and its steps stay within reach.
  await page.keyboard.press('Escape')
  await expect(steps).toHaveCount(0)
  await expect(details).toContainText('SetupBy hand ✓')
  await expect(foot(sheet)).toHaveText(['Hand-setup steps', 'Move to the Black hole', 'Untrust'])
  await button(page, 'Hand-setup steps').click()
  await expect(steps.last()).toHaveText(/^Management VLAN: 99, the Infrastructure network \(192\.168\.\d{1,3}\.0\/24\)\. Leave the switch's address on DHCP \(recommended\): the router hands it one there and keeps track of it\. A fixed address in that subnet works too\. Set this last: the switch moves off the LAN\.$/)
})

const [LIVING_ROOM_AP, HALLWAY_EXTENDER, ATTIC_EXTENDER] = ['02:00:00:00:00:22', '02:00:00:00:00:24', '02:00:00:00:00:26']

/**
 * The living room access point on the router's port 3, by cable; the hallway extender on its Wi-Fi,
 * and the attic extender on the hallway extender's. A signed-in phone on the Your network step, once
 * the router knows both extenders are reached over Wi-Fi.
 */
async function extended(testbed: Testbed): Promise<Page> {
  await testbed.sim('snmp', 'access-point', '127.0.3.11', LIVING_ROOM_AP, '--name', 'living-room-ap', '--model', 'Example AP-2', '--port', '3')
  await testbed.sim('snmp', 'access-point', '127.0.3.12', HALLWAY_EXTENDER, '--name', 'hallway-extender', '--model', 'Example AP-2', '--on', LIVING_ROOM_AP, '--signal', '-67')
  await testbed.sim('snmp', 'access-point', '127.0.3.13', ATTIC_EXTENDER, '--name', 'attic-extender', '--model', 'Example AP-2', '--on', HALLWAY_EXTENDER, '--signal', '-70')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  type Item = { spec: { name: string }; status: { over_wifi: boolean } }
  const overWifi = async () =>
    ((await testbed.get('/api/v1/infrastructure')).body as { items: Item[] }).items
      .filter((i) => i.status.over_wifi)
      .map((i) => i.spec.name)
      .sort()
  await expect.poll(overWifi).toEqual(['attic-extender', 'hallway-extender'])
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  return page
}

test('an extender reached over Wi-Fi waits for the owner’s Trust, and one behind it waits for that one first; the access point it joined, found by cable, doesn’t (#170, #175, #203)', async ({ testbed }) => {
  await testbed.start()
  const page = await extended(testbed)
  await expect(row(page, /living-room-ap/)).toHaveAccessibleName('living-room-ap')
  await expect(row(page, /hallway-extender/)).toHaveAccessibleName('hallway-extender Untrusted')
  await expect(row(page, /attic-extender/)).toHaveAccessibleName('attic-extender Untrusted')

  // The attic extender's Trust waits for the hallway extender's, and the router refuses it too.
  await row(page, /attic-extender/).click()
  await expect(button(page, 'Trust hallway-extender first')).toBeDisabled()
  const attic = await testbed.found('attic-extender')
  const refused = await testbed.request('PATCH', `/api/v1/infrastructure/${attic.id}`, { spec: { trusted: true } })
  expect([refused.status, (refused.body as { code: string }).code]).toEqual([422, 'behind_untrusted'])
  expect((refused.body as { message: string }).message).toBe('"attic-extender" is behind "hallway-extender", which isn\'t trusted yet: trust "hallway-extender" first.')
  await page.keyboard.press('Escape')

  await row(page, /hallway-extender/).click()

  const sheet = page.getByRole('dialog', { name: 'hallway-extender' })
  const details = sheet.getByRole('region', { name: 'Details' })
  // Not trusted yet, it is neither set up nor untrusted: Trust it, or send it to the Black hole.
  await expect(foot(sheet)).toHaveText(['Trust', 'Move to the Black hole'])
  await expect(details).toContainText('SetupNot trusted')
  // Beside its name, the map's disc: the known model's picture, greyed until it is trusted (#176).
  const disc = sheet.getByRole('img', { name: 'Access point, not trusted yet' })
  await expect(disc).toHaveCSS('filter', 'grayscale(1)')
  await expect(disc).toHaveCSS('opacity', '0.4')
  // The appliance doesn't check it until it is trusted.
  const hallway = await testbed.found('hallway-extender')
  const unchecked = await testbed.request('POST', `/api/v1/infrastructure/${hallway.id}/check`)
  expect([unchecked.status, (unchecked.body as { message: string }).message]).toEqual([422, '"hallway-extender" isn\'t trusted yet: trust it first, then check its settings.'])
  const trustAt = await place(button(page, 'Trust'))

  await button(page, 'Trust').click()

  // The next step takes Trust's place.
  await expect(foot(sheet)).toHaveText(['Set up by hand', 'Move to the Black hole', 'Untrust'])
  expect(await place(button(page, 'Set up by hand'))).toEqual(trustAt)
  await expect(details).toContainText('SetupNot checked')
  // Trusted, its disc gets its colour back, the map its tick, and its steps show.
  await expect(sheet.getByRole('img', { name: 'Access point', exact: true })).toHaveCSS('filter', 'none')
  await expect(ticked(row(page, /hallway-extender/))).toBeVisible()
  await button(page, 'Set up by hand').click()
  await expect(handSetup(page).getByRole('listitem').filter({ hasText: 'Extender mode' })).toHaveCount(1)
  await page.keyboard.press('Escape')
  await expect(handSetup(page)).toHaveCount(0)
  await page.keyboard.press('Escape')

  // Then the attic extender's Trust opens up.
  await row(page, /attic-extender/).click()
  await button(page, 'Trust').click()
  await expect(button(page, 'Set up by hand')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(ticked(row(page, /attic-extender/))).toBeVisible()
})

test('a check fails while a port differs from the steps, naming it, and passes once it is set as they say', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await row(page, /hall-switch/).click()
  const { id } = await hallSwitch(testbed)
  type Setup = { status: { hand_setup: { vlans: number[] } | null } }
  await expect.poll(async () => ((await testbed.get(`/api/v1/infrastructure/${id}`)).body as Setup).status.hand_setup).not.toBeNull()
  const { vlans } = ((await testbed.get(`/api/v1/infrastructure/${id}`)).body as Setup).status.hand_setup!
  // Its SNMP and its management set up as the steps say, but its uplink, port 8, left as it came:
  // the LAN alone, which the switch tells over Q-BRIDGE-MIB (#199).
  await testbed.setUpByHand(id)
  await testbed.sim('vlan', '8', '--on', SWITCH)
  await button(page, 'Set up by hand').click()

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
  await button(page, 'Set up by hand').click()
  await expect(button(page, 'Check settings')).toBeEnabled()
  // A fresh simulator answers for nothing: the switch is as good as unplugged.
  await testbed.restartSimulator()

  await button(page, 'Check settings').click()

  await expect(button(page, 'Check again · no answer')).toBeVisible()
  await expect(page.getByRole('link', { name: 'Open settings' })).toBeVisible()
  await testbed.answering('switch', '127.0.3.10', SWITCH, 'hall-switch', 'Example GS-8')
  await testbed.setUpByHand((await hallSwitch(testbed)).id)
  await button(page, 'Check again · no answer').click()
  await expect(button(page, 'Settings OK ✓')).toBeVisible()
})

test('a switch is named in place, sent to the Black hole and taken out again: trusted by cable it is in the Infrastructure network before Activate, in the Black hole the setup group', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await row(page, /hall-switch/).click()
  const sheet = page.getByRole('dialog')

  const name = sheet.getByRole('textbox', { name: 'Name' })
  await expect(name).toHaveValue('hall-switch')
  await name.fill('Hall switch')
  await name.press('Enter')
  await expect(row(page, /Hall switch/)).toBeVisible()
  // Before Activate one trusted is in the Infrastructure network at the HAL.
  await expect.poll(async () => (await inNetwork(testbed)).infrastructure).toEqual([SWITCH])

  await button(page, 'Move to the Black hole').click()

  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('SetupBlack hole')
  await expect(foot(sheet)).toHaveText(['Take it out of the Black hole'])
  await expect(row(page, /Hall switch/)).toContainText('Black hole')
  expect((await hallSwitch(testbed)).spec.black_hole).toBe(true)
  // The Black hole wins over trust; until Activate it is in the setup group, as every one but a trusted one.
  await expect.poll(() => inSetup(testbed)).toEqual({ setup: [SWITCH], black_hole: [] })

  await button(page, 'Take it out of the Black hole').click()
  await expect(row(page, /Hall switch/)).toHaveAccessibleName('Hall switch')
  expect((await hallSwitch(testbed)).spec.black_hole).toBe(false)
  await expect.poll(async () => (await inNetwork(testbed)).infrastructure).toEqual([SWITCH])
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /Hall switch/)).toContainText('Black hole')
})

test('names, trust and the Black hole survive a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('switch', '127.0.3.10', SWITCH, 'hall-switch', 'Example GS-8')
  const page = await extended(testbed)
  await row(page, /living-room-ap/).click()
  await page.getByRole('dialog').getByRole('textbox', { name: 'Name' }).fill('Living room')
  // Trusted by cable, an access point's own rule for its port and its Wi-Fi, at once.
  await button(page, 'Set up by hand').click()
  await expect(handSetup(page).getByRole('list', { name: 'Hand-setup steps' })).toContainText('Wi-Fi: a VLAN per client from RADIUS')
  await page.keyboard.press('Escape')
  await expect(handSetup(page)).toHaveCount(0)
  await page.keyboard.press('Escape')
  await row(page, /hallway-extender/).click()
  await button(page, 'Trust').click()
  await expect(button(page, 'Set up by hand')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(ticked(row(page, /hallway-extender/))).toBeVisible()
  await row(page, /hall-switch/).click()
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /hall-switch/)).toContainText('Black hole')

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await expect(row(page, /Living room/)).toHaveAccessibleName('Living room')
  await expect(ticked(row(page, /hallway-extender/))).toBeVisible()
  await expect(row(page, /attic-extender/)).toHaveAccessibleName('attic-extender Untrusted')
  await expect(row(page, /hall-switch/)).toContainText('Black hole')
  // From Activate on it is black-holed at the HAL.
  await testbed.activate()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability.black_hole).toEqual([SWITCH])
})
