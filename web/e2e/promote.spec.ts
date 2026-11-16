// Promoting a device out of Untrusted, at phone width: from the daily view, a device's sheet moves
// it to another access group, the same way the Devices step of first boot does. The core hands the
// simulator the device in its new group, without Untrusted's throttle, every other signed-in phone
// has the move within a second, and it survives a restart of the core. The same control moves a
// device between any two groups, the Black hole included.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

const tabs = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })

/** What the simulator says the core last handed each area. */
async function areas(testbed: Testbed) {
  return JSON.parse(await testbed.sim('show'))
}

/** Who is in each access group that routes, as the simulator was handed them, and who is black-holed. */
async function placed(testbed: Testbed) {
  const { reachability } = await areas(testbed)
  const groups = Object.fromEntries(reachability.groups.map((g: { id: string; devices: string[] }) => [g.id, g.devices]))
  return { ...groups, black_hole: reachability.black_hole }
}

/** The devices the simulator was told to throttle, by group. */
async function throttled(testbed: Testbed) {
  const { rate_limits } = await areas(testbed)
  return Object.fromEntries(rate_limits.groups.map((g: { id: string; devices: string[] }) => [g.id, g.devices]))
}

/** The access group chooser of the open device sheet named `name`. */
const chooser = (page: Page, name: string) => page.getByRole('dialog', { name }).getByRole('radiogroup', { name: 'Access group' })

test('a device in Untrusted is promoted to Home from the phone, and the simulator routes it there without the throttle', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet')
  await expect.poll(() => throttled(testbed)).toEqual({ untrusted: [TABLET] })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  // Home's card names the device waiting in Untrusted; Untrusted's sheet lists it, and its row opens
  // its own sheet over that one.
  await page.getByRole('button', { name: /1 untrusted device/ }).click()
  const untrusted = page.getByRole('dialog', { name: 'Untrusted' })
  await untrusted.getByRole('button', { name: /tablet/ }).click()
  const groups = chooser(page, 'tablet')
  await expect(groups.getByRole('radio')).toHaveText(['Home', 'Visitors', 'Untrusted', 'Black hole'].map((g) => new RegExp(g)))
  await expect(groups.getByRole('radio', { name: 'Untrusted' })).toBeChecked()

  await groups.getByRole('radio', { name: 'Home' }).click()

  await expect(groups.getByRole('radio', { name: 'Home' })).toBeChecked()
  await expect(untrusted.getByRole('button', { name: /tablet/ })).toHaveCount(0)
  await expect.poll(() => placed(testbed)).toEqual({ home: [TABLET], visitors: [], untrusted: [], black_hole: [] })
  await expect.poll(() => throttled(testbed)).toEqual({ untrusted: [] })
})

test('the move shows on another signed-in phone within a second, and survives a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet')
  const [page, other] = [await testbed.phone({ signedIn: true }), await testbed.phone({ signedIn: true })]
  for (const p of [page, other]) {
    await p.goto('/')
    await tabs(p).getByRole('button', { name: 'Devices' }).click()
    await expect(p.getByRole('main').getByRole('button', { name: /tablet/ })).toContainText('Untrusted')
  }

  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  await chooser(page, 'tablet').getByRole('radio', { name: 'Visitors' }).click()

  await expect(other.getByRole('main').getByRole('button', { name: /tablet/ })).toContainText('Visitors', { timeout: 1_000 })

  await testbed.restartCore()
  await page.reload()
  await expect(page.getByRole('main').getByRole('button', { name: /tablet/ })).toContainText('Visitors')
  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  await expect(chooser(page, 'tablet').getByRole('radio', { name: 'Visitors' })).toBeChecked()
  await expect.poll(() => placed(testbed)).toEqual({ home: [], visitors: [TABLET], untrusted: [], black_hole: [] })
  await expect.poll(() => throttled(testbed)).toEqual({ untrusted: [] })
})

test('the same control moves a device between any two groups, into the Black hole and back into Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await tabs(page).getByRole('button', { name: 'Family' }).click()
  await page.getByRole('main').getByRole('button', { name: /Home/ }).click()
  await page.getByRole('dialog', { name: 'Home' }).getByRole('button', { name: /tablet/ }).click()
  const groups = chooser(page, 'tablet')

  await groups.getByRole('radio', { name: 'Black hole' }).click()
  await expect(groups.getByRole('radio', { name: 'Black hole' })).toBeChecked()
  await expect.poll(() => placed(testbed)).toEqual({ home: [], visitors: [], untrusted: [], black_hole: [TABLET] })

  await groups.getByRole('radio', { name: 'Untrusted' }).click()
  await expect(groups.getByRole('radio', { name: 'Untrusted' })).toBeChecked()
  await expect.poll(() => placed(testbed)).toEqual({ home: [], visitors: [], untrusted: [TABLET], black_hole: [] })
  await expect.poll(() => throttled(testbed)).toEqual({ untrusted: [TABLET] })
})
