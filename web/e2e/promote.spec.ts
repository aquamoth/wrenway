// Promoting a device out of Untrusted, at phone width: from the daily view, a device's sheet moves
// it to another access group, the same way the Devices step of first boot does. The core hands the
// simulator the device in its new group, without Untrusted's throttle, every other signed-in phone
// has the move within a second, and it survives a restart of the core. The same control moves a
// device between any two groups, the Black hole included.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

const tabs = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })

/** What the simulator says the core last handed each area. */
async function areas(testbed: Testbed) {
  return JSON.parse(await testbed.sim('show'))
}

/** Who is in each access group that routes, as the simulator was handed them, and who is black-holed. */
async function placedNow(testbed: Testbed) {
  const { reachability } = await areas(testbed)
  const groups = Object.fromEntries(reachability.groups.map((g: { id: string; devices: string[] }) => [g.id, g.devices]))
  return { ...groups, black_hole: reachability.black_hole }
}

/** The devices the simulator was told to throttle, by group. */
async function throttledNow(testbed: Testbed) {
  const { rate_limits } = await areas(testbed)
  return Object.fromEntries(rate_limits.groups.map((g: { id: string; devices: string[] }) => [g.id, g.devices]))
}

/** The access group chooser of the open device sheet named `name`. */
const groupChooser = (page: Page, name: string) => page.getByRole('dialog', { name }).getByRole('radiogroup', { name: 'Access group' })

test('a device in Untrusted is promoted to Home from the phone, and the simulator routes it there without the throttle', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet')
  await expect.poll(() => throttledNow(testbed)).toEqual({ untrusted: [TABLET] })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  // Home's card names the device waiting in Untrusted; Untrusted's sheet lists it, and its row opens
  // its own sheet over that one.
  await page.getByRole('button', { name: /1 untrusted device/ }).click()
  const untrusted = page.getByRole('dialog', { name: 'Untrusted' })
  await untrusted.getByRole('button', { name: /tablet/ }).click()
  const chooser = groupChooser(page, 'tablet')
  await expect(chooser.getByRole('radio')).toHaveText(['Home', 'Visitors', 'Untrusted', 'Black hole'].map((g) => new RegExp(g)))
  await expect(chooser.getByRole('radio', { name: 'Untrusted' })).toBeChecked()

  await chooser.getByRole('radio', { name: 'Home' }).click()

  await expect(chooser.getByRole('radio', { name: 'Home' })).toBeChecked()
  await expect(untrusted.getByRole('button', { name: /tablet/ })).toHaveCount(0)
  await expect.poll(() => placedNow(testbed)).toEqual({ home: [TABLET], visitors: [], untrusted: [], infrastructure: [], black_hole: [] })
  await expect.poll(() => throttledNow(testbed)).toEqual({ untrusted: [] })
})

test('the move shows on another signed-in phone within a second, and survives a restart of the core', { tag: '@timing' }, async ({ testbed }) => {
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
  await groupChooser(page, 'tablet').getByRole('radio', { name: 'Visitors' }).click()

  await expect(other.getByRole('main').getByRole('button', { name: /tablet/ })).toContainText('Visitors', { timeout: 1_000 })

  // While the core is stopped, another device asks for an address. The simulator keeps what the old
  // core handed it, so only the new core, reading the move from its store, can hand it what follows.
  await testbed.stopCore()
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop')
  await testbed.startCore()

  await page.reload()
  await expect(page.getByRole('main').getByRole('button', { name: /tablet/ })).toContainText('Visitors')
  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  await expect(groupChooser(page, 'tablet').getByRole('radio', { name: 'Visitors' })).toBeChecked()
  await expect.poll(() => placedNow(testbed)).toEqual({ home: [], visitors: [TABLET], untrusted: [LAPTOP], infrastructure: [], black_hole: [] })
  await expect.poll(() => throttledNow(testbed)).toEqual({ untrusted: [LAPTOP] })
})

test('the same control moves a device between any two groups, into the Black hole and back into Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await tabs(page).getByRole('button', { name: 'Family' }).click()
  await page.getByRole('main').getByRole('button', { name: /^Home/ }).click()
  await page.getByRole('dialog', { name: 'Home' }).getByRole('button', { name: /tablet/ }).click()
  const chooser = groupChooser(page, 'tablet')

  await chooser.getByRole('radio', { name: 'Black hole' }).click()
  await expect(chooser.getByRole('radio', { name: 'Black hole' })).toBeChecked()
  await expect.poll(() => placedNow(testbed)).toEqual({ home: [], visitors: [], untrusted: [], infrastructure: [], black_hole: [TABLET] })

  await chooser.getByRole('radio', { name: 'Untrusted' }).click()
  await expect(chooser.getByRole('radio', { name: 'Untrusted' })).toBeChecked()
  await expect.poll(() => placedNow(testbed)).toEqual({ home: [], visitors: [], untrusted: [TABLET], infrastructure: [], black_hole: [] })
  await expect.poll(() => throttledNow(testbed)).toEqual({ untrusted: [TABLET] })
})
