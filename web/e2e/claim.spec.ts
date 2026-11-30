// The claim, at phone width: from the moment the admin password is saved, the device it was saved
// from drives setup. It is placed in Home and alone has the internet until Activate; every other
// device stays in Untrusted and black-holed. Two browsers on simulated devices, each reaching the
// core from its own device's address (`testbed.phone({ device })`).
import { PASSWORD, expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

/** Who the simulator was last handed in each routed access group, and who is black-holed. */
async function routed(testbed: Testbed) {
  const { reachability } = JSON.parse(await testbed.sim('show')) as {
    reachability: { groups: { id: string; devices: string[] }[]; black_hole: string[] }
  }
  return {
    groups: Object.fromEntries(reachability.groups.map((g) => [g.id, g.devices])),
    black_hole: reachability.black_hole,
  }
}

/** The id of the device driving setup, as the `setup` resource says (the testbed must be signed in). */
async function drivenBy(testbed: Testbed) {
  return ((await testbed.get('/api/v1/setup')).body as { status: { driven_by: string | null } }).status.driven_by
}

const nobody = { home: [], visitors: [], untrusted: [] }

test('the device that saves the password gets internet in Home, the other stays black-holed in Untrusted, across a restart', async ({ testbed }) => {
  await testbed.start()
  const tabletId = await testbed.device(TABLET, 'tablet')
  await testbed.device(LAPTOP, 'laptop')
  const onTheTablet = await testbed.phone({ device: TABLET })
  await onTheTablet.goto('/')
  await onTheTablet.getByRole('button', { name: 'Continue without internet' }).click()
  await onTheTablet.getByLabel('Admin password').fill(PASSWORD)
  // Before the password is saved nobody is routed, the tablet included.
  expect(await routed(testbed)).toEqual({ groups: nobody, black_hole: [TABLET, LAPTOP] })

  await onTheTablet.getByRole('button', { name: 'Next', exact: true }).click()

  await expect(onTheTablet.getByRole('heading', { name: 'Scan your network' })).toBeVisible()
  await onTheTablet.getByRole('button', { name: 'Skip' }).click()
  await expect(onTheTablet.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  const tablet = onTheTablet.getByRole('button', { name: /tablet/ })
  await expect(tablet).toContainText('this device')
  await expect(tablet).toContainText('Home')
  await expect(onTheTablet.getByRole('button', { name: /laptop/ })).toContainText('Untrusted')
  expect(await routed(testbed)).toEqual({ groups: { ...nobody, home: [TABLET] }, black_hole: [LAPTOP] })
  await testbed.signIn()
  expect(await drivenBy(testbed)).toBe(tabletId)

  // A restart of the core, with a fresh simulator meanwhile, so what it shows is what the restarted
  // core handed it.
  await testbed.stopCore()
  await testbed.restartSimulator()
  await testbed.startCore()

  await expect.poll(() => routed(testbed)).toEqual({ groups: { ...nobody, home: [TABLET] }, black_hole: [LAPTOP] })
  expect(await drivenBy(testbed)).toBe(tabletId)
})
