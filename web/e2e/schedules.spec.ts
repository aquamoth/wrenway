// Schedules at phone width: made and changed on the Family tab, and carried out by the core on the
// simulator's clock. While a block runs, the internet off area the simulator was handed names the
// schedule's groups and their management stays reachable; the simulator wakes the core when a block
// starts or ends, and when its clock is set (`wrenway-sim clock`), so a DST change and a clock jump
// are just times the core works the blocks out from.
//
// 2030-01-07 is a Monday. A fresh simulator tells UTC (the testbed starts it so).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

/** A signed-in phone on an activated appliance, on the Family tab. */
async function onFamily(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#family')
  await expect(page.getByRole('heading', { name: 'Family Wi-Fi', level: 1 })).toBeVisible()
  return page
}

const WEEK = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday']

/** Makes a schedule through the API, every day from `start` to `end`. */
async function schedule(testbed: Testbed, name: string, groups: string[], start: string, end: string) {
  const { status } = await testbed.request('POST', '/api/v1/schedules', { spec: { name, groups, blocks: [{ days: WEEK, start, end }] } })
  expect(status).toBe(201)
}

type Areas = { internet_off: { groups: { id: string; until: string | null }[] } | null; reachability: { groups: { id: string; management: boolean }[] } }

/** What the core last handed the simulator, by `wrenway-sim show`. */
async function areas(testbed: Testbed): Promise<Areas> {
  return JSON.parse(await testbed.sim('show')) as Areas
}

/** The groups whose internet the simulator was last told is off, with until when. */
async function internetOff(testbed: Testbed) {
  return (await areas(testbed)).internet_off?.groups ?? []
}

/** A group's card on the Family tab: its button reads its name and how many devices it has. */
const groupCard = (page: Page, name: string) =>
  page.getByRole('main').locator('div.rounded-2xl', { has: page.getByRole('button', { name: new RegExp(`^${name} \\d+ devices?$`) }) })
const scheduleRow = (page: Page, name: string) => page.getByRole('main').getByRole('button', { name: new RegExp(`^${name}`) })

test('a schedule made on the Family tab turns its groups’ internet off while its block runs, and their management stays reachable', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  const page = await onFamily(testbed)
  await expect(page.getByText('No schedules.')).toBeVisible()
  await expect(groupCard(page, 'Home')).toContainText('Online')

  await page.getByRole('button', { name: '+ New schedule' }).click()
  const sheet = page.getByRole('dialog', { name: 'New schedule' })
  await expect(sheet.getByRole('button', { name: 'Create · needs a name' })).toBeDisabled()
  await sheet.getByRole('textbox', { name: 'Name' }).fill('Homework')
  await expect(sheet.getByRole('button', { name: 'Create · needs a group' })).toBeDisabled()
  await sheet.getByRole('button', { name: /Home/ }).click()
  await expect(sheet.getByRole('button', { name: 'Monday' })).toHaveAttribute('aria-pressed', 'true')
  await expect(sheet.getByRole('button', { name: 'Saturday' })).toHaveAttribute('aria-pressed', 'false')
  await sheet.getByLabel('Off from').fill('11:00')
  await sheet.getByLabel('Back on').fill('13:00')
  await sheet.getByRole('button', { name: 'Create', exact: true }).click()
  await expect(sheet).toBeHidden()

  await expect(scheduleRow(page, 'Homework')).toContainText('11:00–13:00 · Weekdays · Home')
  await expect(scheduleRow(page, 'Homework')).toContainText('Running until Mon 13:00')
  await expect(groupCard(page, 'Home')).toContainText('Internet off · Homework until Mon 13:00')
  await expect(groupCard(page, 'Visitors')).toContainText('Online')
  expect(await internetOff(testbed)).toEqual([{ id: 'home', until: '2030-01-07T13:00:00Z' }])
  const home = (await areas(testbed)).reachability.groups.find((g) => g.id === 'home')
  expect(home?.management).toBe(true)
  // The page is served by the appliance's management, which stays reachable: it is still live.
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await expect(groupCard(page, 'Untrusted')).toContainText('1 device')
})

test('when the block ends the simulator wakes the core, the internet comes back on, and the next block is shown', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await schedule(testbed, 'Homework', ['home'], '11:00', '13:00')
  const page = await onFamily(testbed)
  await testbed.sim('clock', '2030-01-07T12:59:55Z')
  await expect(groupCard(page, 'Home')).toContainText('Internet off · Homework until Mon 13:00')
  expect(await internetOff(testbed)).toEqual([{ id: 'home', until: '2030-01-07T13:00:00Z' }])

  // Nobody does anything: five seconds later, by the simulator's clock, the block ends.
  await expect(groupCard(page, 'Home')).toContainText('Online · Homework Tue 11:00', { timeout: 15_000 })
  expect(await internetOff(testbed)).toEqual([])
})

test('a deactivated schedule turns nothing off until it is activated again from its sheet', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T22:00:00Z')
  await testbed.activate()
  await schedule(testbed, 'Bedtime', ['home', 'visitors'], '21:00', '07:00')
  const page = await onFamily(testbed)
  expect((await internetOff(testbed)).map((g) => g.id)).toEqual(['home', 'visitors'])

  await scheduleRow(page, 'Bedtime').click()
  const sheet = page.getByRole('dialog', { name: 'Bedtime' })
  await expect(sheet).toContainText('Running until Tue 07:00')
  await sheet.getByRole('button', { name: 'Deactivate' }).click()

  await expect(sheet).toContainText('Deactivated')
  await expect(sheet.getByRole('button', { name: 'Activate' })).toBeVisible()
  await expect.poll(() => internetOff(testbed)).toEqual([])
  await expect(scheduleRow(page, 'Bedtime')).toContainText('Deactivated')
  await expect(groupCard(page, 'Home')).toContainText('Online')
  await expect(groupCard(page, 'Home')).not.toContainText('Bedtime')

  await sheet.getByRole('button', { name: 'Activate' }).click()
  await expect(sheet).toContainText('Running until Tue 07:00')
  await expect.poll(async () => (await internetOff(testbed)).map((g) => g.id)).toEqual(['home', 'visitors'])
})

test('a schedule is changed in place from its sheet, and Delete asks again before its internet comes back on', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T22:00:00Z')
  await testbed.activate()
  await schedule(testbed, 'Bedtime', ['home'], '21:00', '07:00')
  const [page, other] = [await onFamily(testbed), await onFamily(testbed)]

  await scheduleRow(page, 'Bedtime').click()
  const sheet = page.getByRole('dialog', { name: 'Bedtime' })
  await sheet.getByRole('textbox', { name: 'Name' }).fill('Night')
  await sheet.getByRole('textbox', { name: 'Name' }).press('Enter')
  await expect(scheduleRow(other, 'Night')).toBeVisible({ timeout: 1_000 })
  const night = page.getByRole('dialog', { name: 'Night' })
  await night.getByRole('button', { name: /Visitors/ }).click()
  await expect(night.getByRole('button', { name: /Visitors/ })).toHaveAttribute('aria-pressed', 'true')
  await expect.poll(async () => (await internetOff(testbed)).map((g) => g.id)).toEqual(['home', 'visitors'])
  await night.getByLabel('Back on').fill('23:30')
  await night.getByLabel('Back on').blur()
  await expect(night).toContainText('Running until Mon 23:30')
  await expect(scheduleRow(other, 'Night')).toContainText('21:00–23:30 · Every day · Home, Visitors')

  await night.getByRole('button', { name: 'Delete', exact: true }).click()
  await expect(night.getByRole('button', { name: 'Keep it' })).toBeVisible()
  await night.getByRole('button', { name: 'Delete Night' }).click()
  await expect(night).toBeHidden()
  await expect(other.getByText('No schedules.')).toBeVisible()
  await expect.poll(() => internetOff(testbed)).toEqual([])
})

test('a block keeps its hours on the wall across the night the clocks go forward', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await schedule(testbed, 'Night', ['home'], '23:00', '07:00')
  const page = await onFamily(testbed)
  // New York: the clocks go from 02:00 to 03:00 on Sunday 2030-03-10. It is 06:59:55 on the wall,
  // summer time already, inside the block from 23:00 to 07:00.
  await testbed.sim('clock', '2030-03-10T06:59:55', '--zone', 'America/New_York')

  await expect(groupCard(page, 'Home')).toContainText('Internet off · Night until Sun 07:00')
  // 07:00 on summer time is 11:00 UTC; on winter time it would have been 12:00.
  expect(await internetOff(testbed)).toEqual([{ id: 'home', until: '2030-03-10T11:00:00Z' }])

  await expect(groupCard(page, 'Home')).toContainText('Online · Night Sun 23:00', { timeout: 15_000 })
  expect(await internetOff(testbed)).toEqual([])
  const { body } = await testbed.get('/api/v1/schedules/1')
  expect((body as { status: { next: { start: string } } }).status.next.start).toBe('2030-03-10T23:00:00-04:00')
})

test('a clock that jumps into a block turns the internet off at once, and one that jumps back out turns it on', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await schedule(testbed, 'Bedtime', ['home'], '21:00', '07:00')
  const page = await onFamily(testbed)
  await expect(groupCard(page, 'Home')).toContainText('Online · Bedtime Mon 21:00')

  await testbed.sim('clock', '2030-01-09T23:00:00Z')
  await expect(groupCard(page, 'Home')).toContainText('Internet off · Bedtime until Thu 07:00')
  expect(await internetOff(testbed)).toEqual([{ id: 'home', until: '2030-01-10T07:00:00Z' }])

  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await expect(groupCard(page, 'Home')).toContainText('Online · Bedtime Mon 21:00')
  expect(await internetOff(testbed)).toEqual([])
})

test('schedules survive a restart of the core, which works out from the time whether a block runs', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await schedule(testbed, 'Bedtime', ['home'], '21:00', '07:00')

  // While the core is down, the clock moves into the block: the core restarts in the middle of it.
  await testbed.stopCore()
  await testbed.sim('clock', '2030-01-07T22:00:00Z')
  await testbed.startCore()
  const page = await onFamily(testbed)

  await expect(scheduleRow(page, 'Bedtime')).toContainText('Running until Tue 07:00')
  await expect(groupCard(page, 'Home')).toContainText('Internet off · Bedtime until Tue 07:00')
  await expect.poll(() => internetOff(testbed)).toEqual([{ id: 'home', until: '2030-01-08T07:00:00Z' }])
})
