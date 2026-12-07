// What the router hears shows up by itself, at phone width (#168): there is no scan. The simulator's
// switches, access points and printers answer SNMP from addresses of their own on the loopback
// (`testbed.answering`), and are heard online there; the core asks each new one what it is. First
// boot's Your network step draws the switches and access points heard so far on its map, live (#175);
// a printer, which has a fixed address and never asked for one, joins the devices, in Untrusted.
import type { Page } from '@playwright/test'
import { PASSWORD, expect, test, type Testbed } from './testbed'

const STEP = 'Your network'

/** A signed-in phone on the Your network step, as the owner is once the password is saved. */
async function onTheStep(testbed: Testbed): Promise<Page> {
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: STEP })).toBeVisible()
  return page
}

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
/** An item on the step's map. */
const item = (page: Page, name: RegExp) => page.getByRole('list', { name: 'Network' }).getByRole('button', { name })

test('the step comes after the admin password, with nothing to scan, and Next goes on to the devices', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Next', exact: true }).click()

  await expect(page.getByRole('heading', { name: STEP })).toBeVisible()
  // The map, with the router at its centre, and nothing else to press but Next.
  await expect(item(page, /^Router/)).toHaveAttribute('aria-current', 'true')
  await expect(page.getByRole('button', { name: /^Scan/ })).toHaveCount(0)
  await expect(button(page, 'Skip')).toHaveCount(0)
  await button(page, 'Next').click()

  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
})

test('the step draws the switches and access points heard, live, and a printer heard joins the devices in Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  await testbed.answering('printer', '127.0.3.12', '02:00:00:00:00:31', 'office-printer', 'Example LP-1')
  const page = await onTheStep(testbed)

  // Reached by cable, it is trusted from the moment it is found (#203).
  await expect(item(page, /hall-switch/)).toHaveAccessibleName('hall-switch')
  const { body } = await testbed.get('/api/v1/infrastructure')
  // The router itself, and the inferred switch its port 1 has (every simulated device is heard there),
  // are infrastructure too, but no switch or access point heard on the network.
  const found = (body as { items: { spec: { kind: string }; status: { adoptable: boolean } }[] }).items.filter((i) => ['switch', 'access_point'].includes(i.spec.kind))
  expect(found).toEqual([expect.objectContaining({ spec: { kind: 'switch', name: 'hall-switch', black_hole: false, trusted: true } })])
  expect(found[0].status.adoptable).toBe(false)

  // One connected while the step is open appears by itself.
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await expect(item(page, /attic-ap/)).toBeVisible()
  await expect(item(page, /hall-switch/)).toBeVisible()
  // Only switches and access points are drawn here: no device.
  await expect(item(page, /office-printer/)).toHaveCount(0)

  // The printer has a fixed address and never asked for one: it is among the devices, named as it
  // names itself, in Untrusted, and in the setup group by its hardware address, like every device.
  // The access point, trusted by cable, brought the Wi-Fi in, whose step comes first (#203).
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your Wi-Fi' })).toBeVisible()
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await expect(page.getByRole('button', { name: /office-printer/ })).toContainText('Untrusted')
  const { reachability } = JSON.parse(await testbed.sim('show'))
  expect(reachability.groups.find((g: { id: string }) => g.id === 'setup').devices).toContain('02:00:00:00:00:31')
})

test('a printer heard while the Devices step is open appears there by itself, in Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'devices' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByText('No devices yet.')).toBeVisible()

  await testbed.answering('printer', '127.0.3.12', '02:00:00:00:00:31', 'office-printer', 'Example LP-1')

  await expect(page.getByRole('button', { name: /office-printer/ })).toContainText('Untrusted')
  await expect(page.getByRole('button', { name: /^Scan/ })).toHaveCount(0)
})

test('what was heard survives a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  const page = await onTheStep(testbed)
  await expect(item(page, /hall-switch/)).toBeVisible()

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: STEP })).toBeVisible()
  await expect(item(page, /hall-switch/)).toBeVisible()
  await expect(button(page, 'Next')).toBeVisible()
})
