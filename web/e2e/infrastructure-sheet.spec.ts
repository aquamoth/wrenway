// A switch's or an access point's bottom sheet, at phone width, from the switches and access points
// step of first boot: every hand-setup step it needs, VLANs and RADIUS included, first (#158), then
// the router's check (it reads the switch over SNMP, as it did when the switch was first heard), then
// Trust, which makes it Reported and leaves the sheet open, showing it so; its name, edited in place;
// and the Black hole, through its access group, which the simulator is handed from Activate on.
// Nothing is adoptable in this build.
import type { Page } from '@playwright/test'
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

test('a found switch’s sheet lists every hand-setup step above Check and Trust; the check passes, and Trust keeps the sheet open, showing it Reported', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await expect(row(page, /hall-switch/)).toContainText('Needs setting up by hand')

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
    /^RADIUS server: [\d.]+, port 1812, with this secret:[a-z0-9]{24}/,
    'RADIUS Disconnect (dynamic authorization) on, from the router, port 3799.',
  ])
  await expect(sheet.getByText('127.0.3.10')).toBeVisible()
  await expect(sheet.getByText('Example GS-8')).toBeVisible()
  await expect(button(page, 'Trust')).toHaveCount(0)
  // The appliance refuses Trust until its check has passed.
  const { id } = await hallSwitch(testbed)
  const refused = await testbed.request('PATCH', `/api/v1/infrastructure/${id}`, { spec: { trusted: true } })
  expect([refused.status, (refused.body as { code: string }).code]).toEqual([422, 'not_checked'])

  await button(page, 'Check its settings').click()

  await expect(sheet.getByText('The router can read it over SNMP')).toBeVisible()
  await expect(steps).toHaveCount(7)
  await expect(row(page, /hall-switch/)).toContainText('Checked, not trusted yet')
  await button(page, 'Trust').click()
  // The sheet stays, showing it trusted, with its hand-setup steps a row of their own.
  await expect(sheet.getByText(/^Trusted\./)).toBeVisible()
  await expect(sheet.getByRole('button', { name: 'Hand-setup steps' })).toBeVisible()
  await expect(row(page, /hall-switch/)).toContainText('Reported')
  expect((await hallSwitch(testbed)).spec.trusted).toBe(true)
  await button(page, 'Done').click()
  await expect(sheet).toBeHidden()
})

test('a check that gets no answer says so in its own button, and passes once the switch answers again', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await row(page, /hall-switch/).click()
  // A fresh simulator answers for nothing: the switch is as good as unplugged. Offline and untrusted,
  // it is gone from the list, but the sheet open on it stays.
  await testbed.restartSimulator()

  await button(page, 'Check its settings').click()

  await expect(button(page, "Check again · it didn't answer")).toBeVisible()
  await expect(button(page, 'Trust')).toHaveCount(0)
  await testbed.answering('switch', '127.0.3.10', SWITCH, 'hall-switch', 'Example GS-8')
  await button(page, "Check again · it didn't answer").click()
  await expect(button(page, 'Trust')).toBeVisible()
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
  await expect(row(page, /Hall switch/)).toContainText('Needs setting up by hand')
  expect((await hallSwitch(testbed)).spec.group).toBe('untrusted')
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /Hall switch/)).toContainText('Black hole')
})

test('names, trust and the Black hole survive a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  const page = await heard(testbed)
  await row(page, /attic-ap/).click()
  await button(page, 'Check its settings').click()
  await page.getByRole('dialog').getByRole('textbox', { name: 'Name' }).fill('Attic')
  // An access point's own rule for its port and its Wi-Fi.
  await expect(page.getByRole('dialog').getByRole('list', { name: 'Hand-setup steps' })).toContainText('Wi-Fi: a VLAN per client from RADIUS')
  await button(page, 'Trust').click()
  await button(page, 'Done').click()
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
