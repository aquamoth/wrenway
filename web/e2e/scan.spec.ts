// The scan step of first boot, at phone width: Scan, or Skip. The core's scan reads every address
// of its range over SNMP; the simulator's switches, access points and printers answer it from
// addresses of their own on the loopback (`testbed.answering`). Only switches and access points are
// listed here; a printer, which has a fixed address and never asked for one, joins the devices.
import type { Page } from '@playwright/test'
import { PASSWORD, expect, test, type Testbed } from './testbed'

/** A signed-in phone on the scan step, as the owner is once the password is saved. */
async function onScanStep(testbed: Testbed): Promise<Page> {
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Scan your network' })).toBeVisible()
  return page
}

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })

/** The scans the appliance has run since it started. */
async function scans(testbed: Testbed) {
  return ((await testbed.get('/api/v1/jobs')).body as { items: unknown[] }).items
}

test('the scan comes after the admin password, and Skip goes on to the devices without scanning', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Next', exact: true }).click()

  await expect(page.getByRole('heading', { name: 'Scan your network' })).toBeVisible()
  await expect(button(page, 'Scan')).toBeVisible()
  await button(page, 'Skip').click()

  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await testbed.signIn()
  expect(await scans(testbed)).toEqual([])
})

test('a scan lists the switches and access points that answer, and scanning again finds one connected since', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  await testbed.answering('printer', '127.0.3.12', '02:00:00:00:00:31', 'office-printer', 'Example LP-1')
  const page = await onScanStep(testbed)
  await expect(page.getByText('Look for everything connected to your network')).toBeVisible()

  await button(page, 'Scan').click()

  await expect(page.getByText('hall-switch')).toBeVisible()
  await expect(page.getByRole('button', { name: /hall-switch/ })).toContainText('Needs setting up by hand')
  await expect(button(page, 'Scan again')).toBeVisible()
  // Only switches and access points are listed here.
  await expect(page.getByText('office-printer')).toHaveCount(0)
  const { body } = await testbed.get('/api/v1/infrastructure')
  // The router itself, and the inferred switch its port 1 has (every simulated device is heard there),
  // are infrastructure too, but no switch or access point a scan found.
  const found = (body as { items: { spec: { kind: string }; status: { adoptable: boolean } }[] }).items.filter((i) => ['switch', 'access_point'].includes(i.spec.kind))
  expect(found).toEqual([expect.objectContaining({ spec: { kind: 'switch', name: 'hall-switch', group: 'untrusted', trusted: false } })])
  expect(found[0].status.adoptable).toBe(false)

  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await button(page, 'Scan again').click()

  await expect(page.getByText('attic-ap')).toBeVisible()
  await expect(page.getByText('hall-switch')).toBeVisible()
  expect(await scans(testbed)).toHaveLength(2)

  // The printer has a fixed address: only the scan found it, and it is among the devices, in Untrusted.
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await expect(page.getByRole('button', { name: /office-printer/ })).toContainText('Untrusted')
})

test('a scan that finds nothing says so, and Next goes on', async ({ testbed }) => {
  await testbed.start()
  const page = await onScanStep(testbed)

  await button(page, 'Scan').click()

  await expect(page.getByText('No switches or access points found.')).toBeVisible()
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
})

test('the Devices step scans the network too, and a device with a fixed address appears there in Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'devices' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByText('No devices yet.')).toBeVisible()
  await testbed.answering('printer', '127.0.3.12', '02:00:00:00:00:31', 'office-printer', 'Example LP-1')

  await button(page, 'Scan the network').click()

  await expect(page.getByRole('button', { name: /office-printer/ })).toContainText('Untrusted')
  await expect(button(page, 'Scan again')).toBeVisible()
  // Before Activate it is in the setup group, by its hardware address, like every device.
  const { reachability } = JSON.parse(await testbed.sim('show'))
  expect(reachability.groups.find((g: { id: string }) => g.id === 'setup').devices).toEqual(['02:00:00:00:00:31'])
  expect(reachability.black_hole).toEqual([])
})

test('what a scan found survives a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  const page = await onScanStep(testbed)
  await button(page, 'Scan').click()
  await expect(page.getByText('hall-switch')).toBeVisible()

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Scan your network' })).toBeVisible()
  await expect(page.getByText('hall-switch')).toBeVisible()
  await expect(button(page, 'Next')).toBeVisible()
  await expect(button(page, 'Scan again')).toBeVisible()
})
