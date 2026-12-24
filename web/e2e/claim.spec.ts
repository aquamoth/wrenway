// The claim, at phone width: from the moment the admin password is saved, the device it was saved
// from drives setup. It is placed in Home and alone has the internet until Activate; every other
// device stays in Untrusted, and in the setup group at the HAL. Two browsers on simulated devices, each reaching the
// core from its own device's address (`testbed.phone({ device })`).
import { PASSWORD, expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

/** Who the simulator was last handed in each access group (the setup group too), and who is black-holed; null before it was. */
async function routed(testbed: Testbed) {
  const { reachability } = JSON.parse(await testbed.sim('show')) as {
    reachability: { groups: { id: string; devices: string[] }[]; black_hole: string[] } | null
  }
  if (!reachability) return null
  return {
    groups: Object.fromEntries(reachability.groups.map((g) => [g.id, g.devices])),
    black_hole: reachability.black_hole,
  }
}

/** The id of the device driving setup, as the `setup` resource says (the testbed must be signed in). */
async function drivenBy(testbed: Testbed) {
  return ((await testbed.get('/api/v1/setup')).body as { status: { driven_by: string | null } }).status.driven_by
}

const nobody = { home: [], visitors: [], untrusted: [], infrastructure: [] }

test('the device that saves the password gets internet in Home, the other stays in the setup group, across a restart', async ({ testbed }) => {
  await testbed.start()
  const tabletId = await testbed.device(TABLET, 'tablet')
  await testbed.device(LAPTOP, 'laptop')
  const onTheTablet = await testbed.phone({ device: TABLET })
  await onTheTablet.goto('/')
  await onTheTablet.getByRole('button', { name: 'Set up' }).click()
  await onTheTablet.getByRole('button', { name: 'Continue without internet' }).click()
  await onTheTablet.getByLabel('Admin password').fill(PASSWORD)
  // Before the password is saved nobody is routed, the tablet included: both are in the setup group.
  expect(await routed(testbed)).toEqual({ groups: { ...nobody, setup: [TABLET, LAPTOP] }, black_hole: [] })

  await onTheTablet.getByRole('button', { name: 'Next', exact: true }).click()

  await expect(onTheTablet.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await onTheTablet.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(onTheTablet.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  const tablet = onTheTablet.getByRole('button', { name: /tablet/ })
  await expect(tablet).toContainText('this device')
  await expect(tablet).toContainText('Home')
  // The laptop is in Home too, as every device found during setup (#203), without Home's access until Activate.
  await expect(onTheTablet.getByRole('button', { name: /laptop/ })).toContainText('Home')
  expect(await routed(testbed)).toEqual({ groups: { ...nobody, home: [TABLET], setup: [LAPTOP] }, black_hole: [] })
  await testbed.signIn()
  expect(await drivenBy(testbed)).toBe(tabletId)

  // A restart of the core, with a fresh simulator meanwhile, so what it shows is what the restarted
  // core handed it.
  await testbed.stopCore()
  await testbed.restartSimulator()
  await testbed.startCore()

  await expect.poll(() => routed(testbed)).toEqual({ groups: { ...nobody, home: [TABLET], setup: [LAPTOP] }, black_hole: [] })
  expect(await drivenBy(testbed)).toBe(tabletId)
})

test('Set up pressed before the page has its claim’s answer moves on, and the late answer doesn’t bring Welcome back', async ({ testbed }) => {
  await testbed.start()
  await testbed.device(TABLET, 'tablet')
  const page = await testbed.phone({ device: TABLET })
  // The router answers the claim at once; the page gets the answer only when the test says so.
  await page.addInitScript(() => {
    const send = window.fetch
    window.fetch = async (...request) => {
      const response = await send(...request)
      if (response.url.endsWith('/setup/takeover')) await new Promise((late) => addEventListener('late', late, { once: true }))
      return response
    }
  })
  const claimed = page.waitForResponse('**/api/v1/setup/takeover')
  await page.goto('/')
  await claimed
  await page.getByRole('button', { name: 'Set up' }).click()
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()

  await page.evaluate(() => new Promise((drawn) => {
    dispatchEvent(new Event('late'))
    setTimeout(drawn, 200)
  }))

  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await expect(page.getByRole('heading', { name: 'Admin password' })).toBeVisible()
})
