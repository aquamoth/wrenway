// A switch's or an access point's bottom sheet, at phone width, from the switches and access points
// step of first boot. Trust comes first (#170): it needs no check, and makes it Reported. Then every
// hand-setup step it needs, VLANs and RADIUS included, and then the router's check (it reads the
// switch over SNMP), which is ruled out until it is trusted. Trust and Check settings sit side by
// side at the foot of the sheet and never move, each showing its own state. Its name is edited in
// place, and the Black hole works through its access group, which the simulator is handed from
// Activate on. Nothing is adoptable in this build.
import type { Locator, Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const SWITCH = '02:00:00:00:00:21'

/** A signed-in phone on the switches and access points step, once the hall switch was heard there. */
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
const row = (page: Page, name: RegExp) => page.getByRole('button', { name })

/** Who the simulator was last handed in the setup group, and who is black-holed. */
async function inSetup(testbed: Testbed) {
  const { reachability } = JSON.parse(await testbed.sim('show')) as {
    reachability: { groups: { id: string; devices: string[] }[]; black_hole: string[] }
  }
  return { setup: reachability.groups.find((g) => g.id === 'setup')?.devices, black_hole: reachability.black_hole }
}

/** The switch as the appliance has it. */
async function hallSwitch(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/infrastructure')
  return (body as { items: { id: string; spec: { name: string; group: string; trusted: boolean } }[] }).items[0]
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
  await expect(row(page, /hall-switch/)).toContainText('Not trusted yet')

  await row(page, /hall-switch/).click()

  const sheet = page.getByRole('dialog')
  const steps = sheet.getByRole('list', { name: 'Hand-setup steps' }).getByRole('listitem')
  // Its ports aren't read before it is trusted, so the steps say the rule the router's plan follows.
  await expect(steps).toHaveText([
    'Leave it on DHCP: the router hands it an address and keeps track of it. A fixed address works too.',
    'Turn on SNMP v2c, read-only, with the community public.',
    /^The port toward the router, and every port to another switch or an access point: trunk\. The LAN untagged \(VLAN 1\), VLANs [\d, ]+ and \d+ tagged\.$/,
    'A port with an unmanaged switch behind it: the LAN untagged, no MAC authentication.',
    'Every other port: MAC authentication (MAB) against the router.',
    /^RADIUS server: [\d.]+, port 1812, with this secret:[a-z0-9]{24}$/,
    'RADIUS Disconnect (dynamic authorization) on, from the router, port 3799.',
  ])
  // The secret has the copy icon, as the Wi-Fi password has.
  await expect(sheet.getByRole('button', { name: 'Copy secret' })).toBeVisible()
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
  await expect(row(page, /hall-switch/)).toContainText('Reported')
  expect((await hallSwitch(testbed)).spec.trusted).toBe(true)
  await expect(check).not.toHaveAttribute('title')
  expect([await place(trusted), await place(check)]).toEqual([trustAt, checkAt])
  // The steps stay, between the two, by role once the router has read its ports.
  await expect(steps.last()).toHaveText('RADIUS Disconnect (dynamic authorization) on, from the router, port 3799.')

  await check.click()

  const ok = button(page, 'Settings OK ✓')
  await expect(ok).toBeVisible()
  expect([await place(trusted), await place(ok)]).toEqual([trustAt, checkAt])
  // Confirmed, its steps fold into a row of their own.
  await expect(steps).toHaveCount(0)
  await sheet.getByRole('button', { name: 'Hand-setup steps' }).click()
  await expect(page.getByRole('dialog', { name: 'Hand-setup steps' }).getByRole('listitem').last()).toHaveText('RADIUS Disconnect (dynamic authorization) on, from the router, port 3799.')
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
  // Before Activate it is in the setup group at the HAL, whatever its own group: the router reads it all the same.
  expect(await inSetup(testbed)).toEqual({ setup: [SWITCH], black_hole: [] })

  await button(page, 'Move to the Black hole').click()

  await expect(sheet.getByText('In the Black hole.')).toBeVisible()
  await expect(row(page, /Hall switch/)).toContainText('Black hole')
  expect((await hallSwitch(testbed)).spec.group).toBe('black_hole')
  expect(await inSetup(testbed)).toEqual({ setup: [SWITCH], black_hole: [] })

  await button(page, 'Take it out of the Black hole').click()
  await expect(row(page, /Hall switch/)).toContainText('Not trusted yet')
  expect((await hallSwitch(testbed)).spec.group).toBe('untrusted')
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /Hall switch/)).toContainText('Black hole')
})

test('names, trust and the Black hole survive a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  const page = await heard(testbed)
  await row(page, /attic-ap/).click()
  await page.getByRole('dialog').getByRole('textbox', { name: 'Name' }).fill('Attic')
  // An access point's own rule for its port and its Wi-Fi.
  await expect(page.getByRole('dialog').getByRole('list', { name: 'Hand-setup steps' })).toContainText('Wi-Fi: a VLAN per client from RADIUS')
  await button(page, 'Trust').click()
  await expect(button(page, 'Trusted ✓')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(row(page, /Attic/)).toContainText('Reported')
  await row(page, /hall-switch/).click()
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /hall-switch/)).toContainText('Black hole')

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Switches and access points' })).toBeVisible()
  await expect(row(page, /Attic/)).toContainText('Reported')
  await expect(row(page, /hall-switch/)).toContainText('Black hole')
  // From Activate on it is black-holed at the HAL.
  await testbed.activate()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability.black_hole).toEqual([SWITCH])
})
