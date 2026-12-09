// Pausing at phone width: an access group from its card on the Family tab or from its sheet, and a
// device from its sheet. The pause button's colour is the state, green while it runs and red while
// it is paused, and its label names what a tap does; no line of text is added and nothing moves.
// Every open page follows within a second, the simulator is handed who is paused, and a pause
// survives a restart of the core.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

/** Tailwind's emerald-600 and red-600 as Chromium computes them: the pause button running, and paused. */
const GREEN = 'oklch(0.596 0.145 163.225)'
const RED = 'oklch(0.577 0.245 27.325)'

async function onTab(testbed: Testbed, tab: string, heading: string): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: tab }).click()
  await expect(page.getByRole('heading', { name: heading, level: 1 })).toBeVisible()
  return page
}

const onFamily = (testbed: Testbed) => onTab(testbed, 'Family', 'Family')

/** A group's card on the Family tab: the button that opens its sheet, named after the group. Its pause button ("⏸ Pause") is not it. */
const card = (page: Page, name: string | RegExp) =>
  page.getByRole('main').getByRole('button', { name }).filter({ hasNotText: /^\W*(Pause|Resume)$/ })

/** The hardware addresses the simulator was last handed as paused. */
async function paused(testbed: Testbed): Promise<string[]> {
  return JSON.parse(await testbed.sim('show')).reachability.paused
}

/** Where every card's buttons sit on the Family tab, to tell that nothing moved. */
async function layout(page: Page) {
  return Promise.all((await page.getByRole('main').getByRole('button').all()).map((b) => b.boundingBox()))
}

test('a group paused from its card stops every device in it, every phone has it at once, and a resume from its sheet restores it', { tag: '@timing' }, async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  await testbed.device('02:00:00:00:00:02', 'laptop', 'home')
  await testbed.device('02:00:00:00:00:03', 'tv', 'visitors')
  const before = JSON.parse(await testbed.sim('show')).reachability
  const [page, other] = [await onFamily(testbed), await onFamily(testbed)]
  const main = page.getByRole('main')
  await expect(main.getByText('Online', { exact: true })).toHaveCount(3)
  const pause = main.getByRole('button', { name: 'Pause Home' })
  await expect(pause).toHaveCSS('background-color', GREEN)
  const unpaused = await layout(page)

  await pause.click()

  const resume = main.getByRole('button', { name: 'Resume Home' })
  await expect(resume).toHaveCSS('background-color', RED)
  await expect(other.getByRole('main').getByRole('button', { name: 'Resume Home' })).toHaveCSS('background-color', RED, { timeout: 1_000 })
  // The group's access, as the appliance worked it out, says so in the line it already had.
  await expect(main.getByText('Paused', { exact: true })).toHaveCount(1)
  await expect(main.getByText('Online', { exact: true })).toHaveCount(2)
  expect(await layout(page)).toEqual(unpaused)
  await expect.poll(() => paused(testbed)).toEqual(['02:00:00:00:00:01', '02:00:00:00:00:02'])

  await card(page, 'Home').click()
  const sheet = page.getByRole('dialog', { name: 'Home' })
  await expect(sheet.getByRole('button', { name: 'Resume Home' })).toHaveCSS('background-color', RED)
  // A device in it keeps its own pause button as it was, and its group's choice says the group is paused.
  await sheet.getByRole('button', { name: /tablet/ }).click()
  const tablet = page.getByRole('dialog', { name: 'tablet' })
  await expect(tablet.getByRole('button', { name: 'Pause tablet' })).toHaveCSS('background-color', GREEN)
  await expect(tablet.getByRole('radio', { name: /Home/ }).getByRole('img', { name: 'Paused' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(tablet).toBeHidden()
  await sheet.getByRole('button', { name: 'Resume Home' }).click()

  await expect(sheet.getByRole('button', { name: 'Pause Home' })).toHaveCSS('background-color', GREEN)
  await expect(other.getByRole('main').getByRole('button', { name: 'Pause Home' })).toHaveCSS('background-color', GREEN, { timeout: 1_000 })
  await expect(other.getByRole('main').getByText('Paused', { exact: true })).toHaveCount(0)
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability).toEqual(before)
})

test('a device paused from its sheet stops only that device, and pauses survive a restart of the core', { tag: '@timing' }, async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  await testbed.device('02:00:00:00:00:02', 'laptop', 'home')
  await testbed.device('02:00:00:00:00:03', 'tv', 'visitors')
  const [page, other] = [await onTab(testbed, 'Devices', 'Devices'), await onTab(testbed, 'Devices', 'Devices')]
  for (const p of [page, other]) await p.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  const device = page.getByRole('dialog', { name: 'tablet' })
  await expect(device.getByRole('button', { name: 'Pause tablet' })).toHaveCSS('background-color', GREEN)
  // A group's choice shows its access only while something stops it.
  await expect(device.getByRole('img', { name: 'Paused' })).toHaveCount(0)

  await device.getByRole('button', { name: 'Pause tablet' }).click()

  await expect(device.getByRole('button', { name: 'Resume tablet' })).toHaveCSS('background-color', RED)
  await expect(other.getByRole('dialog', { name: 'tablet' }).getByRole('button', { name: 'Resume tablet' })).toHaveCSS('background-color', RED, { timeout: 1_000 })
  await expect(device.getByRole('img', { name: 'Paused' }), 'its group still runs').toHaveCount(0)
  await expect.poll(() => paused(testbed)).toEqual(['02:00:00:00:00:01'])
  expect((await testbed.get('/api/v1/groups/home')).body).toMatchObject({ status: { access: 'free' } })

  // Visitors is paused from another client. While the core is stopped a new device asks for an
  // address, so only the restarted core can hand the simulator a state that has it.
  await testbed.request('PATCH', '/api/v1/groups/visitors', { spec: { paused: true } })
  await testbed.stopCore()
  await testbed.sim('lease', '02:00:00:00:00:04', '--hostname', 'phone')
  await testbed.startCore()

  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability.groups[2].devices).toEqual(['02:00:00:00:00:04'])
  expect(await paused(testbed)).toEqual(['02:00:00:00:00:01', '02:00:00:00:00:03'])
  await page.reload()
  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  await expect(device.getByRole('button', { name: 'Resume tablet' })).toHaveCSS('background-color', RED)
  await page.keyboard.press('Escape')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await expect(page.getByRole('main').getByRole('button', { name: 'Resume Visitors' })).toHaveCSS('background-color', RED)
})

test('a device in the Black hole offers no pause, since it reaches nothing anyway', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'stranger', 'black_hole')
  const page = await onTab(testbed, 'Devices', 'Devices')

  await page.getByRole('main').getByRole('button', { name: /stranger/ }).click()

  const device = page.getByRole('dialog', { name: 'stranger' })
  await expect(device.getByText('Every packet is logged and dropped.')).toBeVisible()
  await expect(device.getByRole('button', { name: /Pause|Resume/ })).toHaveCount(0)
  await expect(device.getByRole('img')).toHaveCount(0)
})
