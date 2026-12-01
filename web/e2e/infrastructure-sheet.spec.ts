// A switch's or an access point's bottom sheet, at phone width, from the scan step of first boot:
// its hand-setup steps, the router's check (it reads the switch over SNMP, as the scan does), then
// Trust, which makes it Reported; its name, edited in place; and the Black hole, through its access
// group, which the simulator is handed from Activate on. Nothing is adoptable in this build.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const SWITCH = '02:00:00:00:00:21'

/** A signed-in phone on the scan step, after a scan that found the hall switch. */
async function scanned(testbed: Testbed): Promise<Page> {
  await testbed.answering('switch', '127.0.3.10', SWITCH, 'hall-switch', 'Example GS-8')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await button(page, 'Scan').click()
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

test('a found switch opens in a sheet with its hand-setup steps; the check passes, and Trust makes it Reported', async ({ testbed }) => {
  await testbed.start()
  const page = await scanned(testbed)
  await expect(row(page, /hall-switch/)).toContainText('Needs setting up by hand')

  await row(page, /hall-switch/).click()

  const sheet = page.getByRole('dialog')
  await expect(sheet.getByText('Give it a fixed address, or leave it on DHCP.')).toBeVisible()
  await expect(sheet.getByText('Turn on SNMP v2c, read-only, with the community public.')).toBeVisible()
  await expect(sheet.getByText('127.0.3.10')).toBeVisible()
  await expect(sheet.getByText('Example GS-8')).toBeVisible()
  await expect(button(page, 'Trust')).toHaveCount(0)
  // The appliance refuses Trust until its check has passed.
  const { id } = await hallSwitch(testbed)
  const refused = await testbed.request('PATCH', `/api/v1/infrastructure/${id}`, { spec: { trusted: true } })
  expect([refused.status, (refused.body as { code: string }).code]).toEqual([422, 'not_checked'])

  await button(page, 'Check its settings').click()

  await expect(sheet.getByText('The router can read it over SNMP')).toBeVisible()
  await expect(row(page, /hall-switch/)).toContainText('Checked, not trusted yet')
  await button(page, 'Trust').click()
  await expect(sheet).toBeHidden()
  await expect(row(page, /hall-switch/)).toContainText('Reported')
  expect((await hallSwitch(testbed)).spec.trusted).toBe(true)
})

test('a check that gets no answer says so in its own button, and passes once the switch answers again', async ({ testbed }) => {
  await testbed.start()
  const page = await scanned(testbed)
  // A fresh simulator answers for nothing: the switch is as good as unplugged.
  await testbed.restartSimulator()
  await row(page, /hall-switch/).click()

  await button(page, 'Check its settings').click()

  await expect(button(page, "Check again · it didn't answer")).toBeVisible()
  await expect(button(page, 'Trust')).toHaveCount(0)
  await testbed.answering('switch', '127.0.3.10', SWITCH, 'hall-switch', 'Example GS-8')
  await button(page, "Check again · it didn't answer").click()
  await expect(button(page, 'Trust')).toBeVisible()
})

test('a switch is named in place, sent to the Black hole and taken out again, and stays in the setup group until Activate', async ({ testbed }) => {
  await testbed.start()
  const page = await scanned(testbed)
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
  const page = await scanned(testbed)
  await row(page, /attic-ap/).click()
  await button(page, 'Check its settings').click()
  await page.getByRole('dialog').getByRole('textbox', { name: 'Name' }).fill('Attic')
  await button(page, 'Trust').click()
  await expect(row(page, /Attic/)).toContainText('Reported')
  await row(page, /hall-switch/).click()
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /hall-switch/)).toContainText('Black hole')

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Scan your network' })).toBeVisible()
  await expect(row(page, /Attic/)).toContainText('Reported')
  await expect(row(page, /hall-switch/)).toContainText('Black hole')
  // From Activate on it is black-holed at the HAL.
  await testbed.activate()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability.black_hole).toEqual([SWITCH])
})
