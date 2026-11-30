// Overrides at phone width: exceptions made from a schedule's sheet that leave the schedule as it
// is. While a block runs the sheet offers End now and +30 min online; while none runs, Delay 30 min
// and Skip, naming the block it skips. The core carries each out on the simulator's clock: the
// internet off area and the alarm it hands the simulator follow, and so does every group's access
// line. An override survives a restart of the core, and once its block has passed it changes
// nothing.
//
// 2030-01-07 is a Monday. A fresh simulator tells UTC (the testbed starts it so).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const WEEK = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday']

/** An activated appliance whose simulator's clock stands at `now`, with Bedtime on Home every night from 21:00 to 07:00. */
async function bedtime(testbed: Testbed, now: string) {
  await testbed.start()
  await testbed.sim('clock', now)
  await testbed.activate()
  const spec = { name: 'Bedtime', groups: ['home'], blocks: [{ days: WEEK, start: '21:00', end: '07:00' }] }
  expect((await testbed.request('POST', '/api/v1/schedules', { spec })).status).toBe(201)
}

/** A signed-in phone on the Family tab, with Bedtime's sheet open. */
async function bedtimeSheet(testbed: Testbed) {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#family')
  await page.getByRole('main').getByRole('button', { name: /^Bedtime/ }).click()
  const sheet = page.getByRole('dialog', { name: 'Bedtime' })
  await expect(sheet).toBeVisible()
  return { page, sheet }
}

/** The groups whose internet the simulator was last told is off, with until when. */
async function internetOff(testbed: Testbed): Promise<{ id: string; until: string | null }[]> {
  return JSON.parse(await testbed.sim('show')).internet_off?.groups ?? []
}

/** Home's access line on the Family tab, by its words, such as "Internet off · Bedtime until Tue 07:00". */
const access = (page: Page, words: string) => page.getByRole('main').getByText(words, { exact: true })

const BACK_ON_TUESDAY_MORNING = [{ id: 'home', until: '2030-01-08T07:00:00Z' }]

test('skipping the next block keeps the internet on through it, and the block after it runs as usual', async ({ testbed }) => {
  await bedtime(testbed, '2030-01-07T20:00:00Z')
  const { page, sheet } = await bedtimeSheet(testbed)
  await expect(sheet).toContainText('Next Mon 21:00')
  await expect(sheet.getByRole('button', { name: 'End now' })).toHaveCount(0)

  await sheet.getByRole('button', { name: 'Skip Mon 21:00' }).click()

  await expect(sheet).toContainText('Next Tue 21:00')
  await expect(sheet.getByRole('button', { name: 'Skip Tue 21:00' })).toBeVisible()
  await expect(access(page, 'Online · Bedtime Tue 21:00')).toBeVisible()

  // The clock jumps into the skipped block: the internet stays on.
  await testbed.sim('clock', '2030-01-07T22:00:00Z')
  await expect(sheet).toContainText('Next Tue 21:00')
  expect(await internetOff(testbed)).toEqual([])

  // Five seconds before the block after it, by the simulator's clock: it starts by itself.
  await testbed.sim('clock', '2030-01-08T20:59:55Z')
  await expect(access(page, 'Internet off · Bedtime until Wed 07:00')).toBeVisible({ timeout: 15_000 })
  expect(await internetOff(testbed)).toEqual([{ id: 'home', until: '2030-01-09T07:00:00Z' }])
})

test('delaying the next block by 30 minutes starts it 30 minutes later, when the simulator wakes the core', async ({ testbed }) => {
  await bedtime(testbed, '2030-01-07T20:00:00Z')
  const { page, sheet } = await bedtimeSheet(testbed)

  await sheet.getByRole('button', { name: 'Delay 30 min' }).click()

  await expect(sheet).toContainText('Next Mon 21:30 (delayed)')
  await expect(sheet.getByRole('button', { name: 'Skip Mon 21:30' })).toBeVisible()
  await expect(access(page, 'Online · Bedtime Mon 21:30')).toBeVisible()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).alarm.wake_at).toBe('2030-01-07T21:30:00Z')

  await testbed.sim('clock', '2030-01-07T21:29:55Z')
  await expect(access(page, 'Online · Bedtime Mon 21:30')).toBeVisible()
  await expect(access(page, 'Internet off · Bedtime until Tue 07:00')).toBeVisible({ timeout: 15_000 })
  await expect(sheet).toContainText('Running until Tue 07:00')
  expect(await internetOff(testbed)).toEqual(BACK_ON_TUESDAY_MORNING)
})

test('ending the running block turns the internet back on at once', async ({ testbed }) => {
  await bedtime(testbed, '2030-01-07T22:00:00Z')
  const { page, sheet } = await bedtimeSheet(testbed)
  await expect(sheet).toContainText('Running until Tue 07:00')
  await expect(sheet.getByRole('button', { name: /^Skip/ })).toHaveCount(0)
  expect(await internetOff(testbed)).toEqual(BACK_ON_TUESDAY_MORNING)

  await sheet.getByRole('button', { name: 'End now' }).click()

  await expect(sheet).toContainText('Next Tue 21:00')
  await expect(access(page, 'Online · Bedtime Tue 21:00')).toBeVisible()
  await expect.poll(() => internetOff(testbed)).toEqual([])
  const { body } = await testbed.get('/api/v1/revisions')
  expect((body as { items: { status: { summary: string } }[] }).items[0].status.summary).toBe(
    'Ended schedule "Bedtime" early, on Mon 7 Jan at 22:00',
  )
})

test('30 more minutes online during a block turn the internet on now and off again 30 minutes later', async ({ testbed }) => {
  await bedtime(testbed, '2030-01-07T22:00:00Z')
  const { page, sheet } = await bedtimeSheet(testbed)

  await sheet.getByRole('button', { name: '+30 min online' }).click()

  await expect(sheet).toContainText('Next Mon 22:30 (delayed)')
  await expect(access(page, 'Online · Bedtime Mon 22:30')).toBeVisible()
  await expect.poll(() => internetOff(testbed)).toEqual([])

  await testbed.sim('clock', '2030-01-07T22:29:55Z')
  await expect(access(page, 'Internet off · Bedtime until Tue 07:00')).toBeVisible({ timeout: 15_000 })
  expect(await internetOff(testbed)).toEqual(BACK_ON_TUESDAY_MORNING)
})

test('an override survives a restart of the core', async ({ testbed }) => {
  await bedtime(testbed, '2030-01-07T20:00:00Z')
  const { sheet } = await bedtimeSheet(testbed)
  await sheet.getByRole('button', { name: 'Skip Mon 21:00' }).click()
  await expect(sheet).toContainText('Next Tue 21:00')

  // While the core is down, the clock moves into the skipped block.
  await testbed.stopCore()
  await testbed.sim('clock', '2030-01-07T22:00:00Z')
  await testbed.startCore()
  const { page, sheet: after } = await bedtimeSheet(testbed)

  await expect(after).toContainText('Next Tue 21:00')
  await expect(access(page, 'Online · Bedtime Tue 21:00')).toBeVisible()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).alarm.wake_at).toBe('2030-01-08T21:00:00Z')
  expect(await internetOff(testbed)).toEqual([])
})

test('an override whose block has passed changes nothing: a week on, the clock jumps into that night’s block and it runs', async ({ testbed }) => {
  await bedtime(testbed, '2030-01-07T20:00:00Z')
  const { page, sheet } = await bedtimeSheet(testbed)
  await sheet.getByRole('button', { name: 'Skip Mon 21:00' }).click()
  await expect(sheet).toContainText('Next Tue 21:00')

  await testbed.sim('clock', '2030-01-14T22:00:00Z')

  await expect(access(page, 'Internet off · Bedtime until Tue 07:00')).toBeVisible()
  await expect(sheet).toContainText('Running until Tue 07:00')
  expect(await internetOff(testbed)).toEqual([{ id: 'home', until: '2030-01-15T07:00:00Z' }])
})
