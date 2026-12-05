// A takeover, at phone width: one device drives setup at a time, and a second can take it over.
// Before the admin password exists it just takes over; after, it signs in with the password first.
// The first device is told at once, without a reload, loses its session and its internet, and goes
// back to Untrusted; on the new device the wizard starts again, with everything saved still there.
// Two browsers on simulated devices, each reaching the core from its own device's address.
import type { Page } from '@playwright/test'
import { PASSWORD, expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

/** Who the simulator was last handed in Home, and who in the setup group. */
async function routed(testbed: Testbed) {
  const { reachability } = JSON.parse(await testbed.sim('show')) as {
    reachability: { groups: { id: string; devices: string[] }[] }
  }
  const devices = (id: string) => reachability.groups.find((g) => g.id === id)?.devices
  return { home: devices('home'), setup: devices('setup') }
}

/** A device's access group, as the API has it (the testbed must be signed in once the password exists). */
async function groupOf(testbed: Testbed, id: string) {
  return ((await testbed.get(`/api/v1/devices/${id}`)).body as { spec: { group: string } }).spec.group
}
/** The id of the device driving setup, as the `setup` resource says. */
async function drivenBy(testbed: Testbed) {
  return ((await testbed.get('/api/v1/setup')).body as { status: { driven_by: string | null } }).status.driven_by
}

const heading = (page: Page, name: string) => page.getByRole('heading', { name })

test('before the password, a second device takes over setup with a tap, and the first is told at once and lands in Untrusted', async ({ testbed }) => {
  await testbed.start()
  const tabletId = await testbed.device(TABLET, 'tablet')
  const laptopId = await testbed.device(LAPTOP, 'laptop')
  const onTheTablet = await testbed.phone({ device: TABLET })
  await onTheTablet.goto('/')
  await onTheTablet.getByRole('button', { name: 'Set up' }).click()
  await onTheTablet.getByRole('button', { name: 'Continue without internet' }).click()
  await expect(heading(onTheTablet, 'Admin password')).toBeVisible()
  // The tablet opened setup while nobody drove it, so it drives it now.
  await expect.poll(() => drivenBy(testbed)).toBe(tabletId)

  const onTheLaptop = await testbed.phone({ device: LAPTOP })
  await onTheLaptop.goto('/')
  await expect(heading(onTheLaptop, 'Setup is running on another device')).toBeVisible()
  await expect(onTheLaptop.getByText('tablet is setting up the router.')).toBeVisible()
  await onTheLaptop.getByRole('button', { name: 'Take over setup' }).click()

  // The wizard starts again on the laptop, and the tablet is told, with no reload.
  await expect(heading(onTheLaptop, 'Checking your router')).toBeVisible()
  await expect(heading(onTheTablet, 'Setup moved to another device')).toBeVisible()
  await expect(onTheTablet.getByText('laptop took over setup')).toBeVisible()
  expect(await drivenBy(testbed)).toBe(laptopId)
  expect([await groupOf(testbed, tabletId), await groupOf(testbed, laptopId)]).toEqual(['untrusted', 'home'])

  // And back: the tablet takes it over again with a tap.
  await onTheTablet.getByRole('button', { name: 'Take over setup' }).click()
  await expect(heading(onTheTablet, 'Checking your router')).toBeVisible()
  await expect(heading(onTheLaptop, 'Setup moved to another device')).toBeVisible()
})

test('after the password, a second device signs in to take over; the first is signed out, told at once, and loses its internet', async ({ testbed }) => {
  await testbed.start()
  const tabletId = await testbed.device(TABLET, 'tablet')
  const laptopId = await testbed.device(LAPTOP, 'laptop')
  const onTheTablet = await testbed.phone({ device: TABLET })
  await onTheTablet.goto('/')
  await onTheTablet.getByRole('button', { name: 'Set up' }).click()
  await onTheTablet.getByRole('button', { name: 'Continue without internet' }).click()
  await onTheTablet.getByLabel('Admin password').fill(PASSWORD)
  await onTheTablet.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(heading(onTheTablet, 'Switches and access points')).toBeVisible()
  await onTheTablet.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(heading(onTheTablet, 'Your devices')).toBeVisible()
  await testbed.signIn()
  await testbed.request('PATCH', `/api/v1/devices/${laptopId}`, { spec: { name: 'Work laptop' } })
  await expect.poll(() => routed(testbed)).toEqual({ home: [TABLET], setup: [LAPTOP] })

  // The laptop has no session: it signs in with the password, then takes over.
  const onTheLaptop = await testbed.phone({ device: LAPTOP })
  await onTheLaptop.goto('/')
  await onTheLaptop.getByLabel('Admin password').fill(PASSWORD)
  await onTheLaptop.getByRole('button', { name: 'Sign in' }).click()
  await expect(heading(onTheLaptop, 'Setup is running on another device')).toBeVisible()
  await expect(onTheLaptop.getByText('tablet is setting up the router. Take over to carry on here instead; that device is signed out.')).toBeVisible()
  await onTheLaptop.getByRole('button', { name: 'Take over setup' }).click()

  // The tablet is told at once, signed out; the laptop has the internet in Home instead.
  await expect(heading(onTheTablet, 'Setup moved to another device')).toBeVisible()
  await expect(onTheTablet.getByLabel('Admin password')).toBeVisible()
  await expect.poll(() => routed(testbed)).toEqual({ home: [LAPTOP], setup: [TABLET] })
  expect(await groupOf(testbed, tabletId)).toBe('untrusted')

  // On the laptop the wizard starts again at the check, with everything saved still in place.
  await expect(heading(onTheLaptop, 'Checking your router')).toBeVisible()
  await onTheLaptop.getByRole('button', { name: 'Forward' }).click()
  // One step at a time: a second tap before the first has moved the wizard would be lost.
  await expect(heading(onTheLaptop, 'Admin password')).toBeVisible()
  await onTheLaptop.getByRole('button', { name: 'Forward' }).click()
  await expect(heading(onTheLaptop, 'Switches and access points')).toBeVisible()
  await onTheLaptop.getByRole('button', { name: 'Forward' }).click()
  await expect(heading(onTheLaptop, 'Your devices')).toBeVisible()
  const laptop = onTheLaptop.getByRole('button', { name: /Work laptop/ })
  await expect(laptop).toContainText('this device')
  await expect(laptop).toContainText('Home')
  await expect(onTheLaptop.getByRole('button', { name: /tablet/ })).toContainText('Untrusted')

  // The tablet takes it back with the password.
  await onTheTablet.getByLabel('Admin password').fill(PASSWORD)
  await onTheTablet.getByRole('button', { name: 'Take over setup' }).click()
  await expect(heading(onTheTablet, 'Checking your router')).toBeVisible()
  await expect(heading(onTheLaptop, 'Setup moved to another device')).toBeVisible()
  await expect.poll(() => routed(testbed)).toEqual({ home: [TABLET], setup: [LAPTOP] })
})
