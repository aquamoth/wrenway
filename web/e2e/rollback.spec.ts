// Rollback and the confirm window at phone width, on the simulator's clock. A revision's own sheet,
// opened from its row in History, rolls back to it: the appliance returns to that revision in every
// area, as a new revision, and the change is risky. It is pending for 90 seconds by the HAL's clock
// and reverts unless the page that made it confirms, which it does by itself once its live socket
// reconnects under the new state. Meanwhile every signed-in page shows a banner; a revert is a
// revision of its own, and every page hears it.
//
// 2030-01-07 is a Monday. A fresh simulator tells UTC (the testbed starts it so).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

type Areas = {
  reachability: { groups: { id: string; devices: string[] }[] } | null
  rate_limits: { groups: { id: string; devices: string[] }[] } | null
  alarm: { wake_at: string | null } | null
}
type Window = { id: string; status: { deadline: string } }

async function areas(testbed: Testbed): Promise<Areas> {
  return JSON.parse(await testbed.sim('show')) as Areas
}

/** The access group the simulator was last told `mac` is in, by its reachability area. */
async function groupOf(testbed: Testbed, mac: string) {
  return (await areas(testbed)).reachability?.groups.find((g) => g.devices.includes(mac))?.id
}

/** The devices the simulator was last told to throttle, as Untrusted's. */
async function throttled(testbed: Testbed) {
  return (await areas(testbed)).rate_limits?.groups.find((g) => g.id === 'untrusted')?.devices
}

/** A signed-in phone on the Home tab. */
async function onHome(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  return page
}

/** Opens the History sheet from the Home tab, and gives its rows. */
async function openHistory(page: Page) {
  await page.getByRole('main').getByRole('button', { name: 'History' }).click()
  return page.getByRole('dialog', { name: 'History' }).getByRole('listitem')
}

/** Rolls back to revision `id` through the API, as a script would: no page confirms it. Gives the window it opened. */
async function rollBackByScript(testbed: Testbed, id: string): Promise<Window> {
  const { status, body } = await testbed.request('POST', `/api/v1/revisions/${id}/rollback`)
  expect(status).toBe(201)
  return body as Window
}

test('rolling back from History hands the simulator that revision in every area, and the page confirms it by itself', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.request('PATCH', '/api/v1/groups/home', { spec: { name: 'Family' } })
  const page = await onHome(testbed)
  const rows = await openHistory(page)
  await expect(rows).toHaveText([/^Renamed access group "Home" to "Family"/, /^Moved device "tablet" to Home/, /^Activated/])
  await expect(rows.first().getByRole('button'), 'the newest is where the appliance is now').toHaveCount(0)

  await rows.last().getByRole('button').click()
  const sheet = page.getByRole('dialog', { name: 'Revision 1' })
  await sheet.getByRole('button', { name: 'Roll back to revision 1' }).click()
  await expect(sheet).toBeHidden()

  await expect(rows.first()).toHaveText(/^Rolled back to revision 1.* · root, web UI$/)
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('untrusted')
  expect(await throttled(testbed)).toEqual([TABLET])
  // Confirmed with no tap: the window is gone, and with it the banner.
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  await expect(page.getByRole('alert')).toBeHidden()

  // Long past the 90 seconds by the simulator's clock, nothing reverts. (The core handles the
  // simulator's reports in order, so once it lists the laptop it has handled the clock's too.)
  await testbed.sim('clock', '2030-01-07T12:10:00Z')
  await testbed.device('02:00:00:00:00:02', 'laptop')
  await expect(rows.first()).toHaveText(/^Rolled back to revision 1/)
  expect(await groupOf(testbed, TABLET)).toBe('untrusted')
})

test('while a change is pending every signed-in page shows the banner without moving anything, and with no confirm it reverts and every page is told', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const [page, other] = [await onHome(testbed), await onHome(testbed)]
  // A control above anything the rollback itself changes on the Home tab.
  const card = page.getByRole('main').getByRole('button', { name: /^1 device/ })
  const before = await card.boundingBox()

  const { status: { deadline } } = await rollBackByScript(testbed, '1')

  for (const p of [page, other]) {
    await expect(p.getByRole('alert')).toContainText('Rolled back to revision 1')
    await expect(p.getByRole('alert')).toContainText(`Reverts at ${deadline.slice(11, 19)} unless confirmed`)
  }
  expect(await card.boundingBox(), 'the banner moves nothing under it').toEqual(before)
  expect(await groupOf(testbed, TABLET)).toBe('untrusted')

  // Nobody confirms: the simulator's clock reaches the deadline.
  await testbed.sim('clock', deadline)

  for (const p of [page, other]) {
    await expect(p.getByRole('alert')).toBeHidden()
    const rows = await openHistory(p)
    await expect(rows.first()).toHaveText(/^Reverted revision 3: nobody confirmed it.* · the appliance$/)
  }
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
  expect(await throttled(testbed)).toEqual([])
})

test('a change pending when the core stops is reverted when it starts', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await onHome(testbed)
  await rollBackByScript(testbed, '1')
  await expect(page.getByRole('alert')).toContainText('Rolled back to revision 1')

  await testbed.restartCore()
  await page.reload()

  const rows = await openHistory(page)
  await expect(rows.first()).toHaveText(/^Reverted revision 3: the appliance restarted before it was confirmed/)
  await expect(page.getByRole('alert')).toBeHidden()
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
})

test('when the simulator reconnects it is handed the running revision again, and the open window keeps its time', async ({ testbed }) => {
  // On the computer's own clock, which a restarted simulator tells again.
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await onHome(testbed)
  const { status: { deadline } } = await rollBackByScript(testbed, '1')

  await testbed.restartSimulator()

  // The pending revision is the running one: every area again, and the alarm at the same deadline.
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('untrusted')
  expect(await throttled(testbed)).toEqual([TABLET])
  const wakeAt = (await areas(testbed)).alarm?.wake_at
  expect(wakeAt && new Date(wakeAt).getTime()).toBe(new Date(deadline).getTime())
  await expect(page.getByRole('alert')).toContainText(`Reverts at ${deadline.slice(11, 19)}`)

  await testbed.sim('clock', deadline)

  await expect(page.getByRole('alert')).toBeHidden()
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
})

/** The summary of the newest revision, through the API. */
async function newest(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/revisions')
  return (body as { items: { status: { summary: string } }[] }).items[0].status.summary
}

/**
 * A signed-in phone on the Home tab whose live socket gets through only while `link.through` says
 * so: set it to false, and every new connection the page opens is closed at once, as if a change
 * had cut this browser off from the appliance. `link.refused` counts them.
 */
async function phoneThatCanBeCutOff(testbed: Testbed) {
  const page = await testbed.phone({ signedIn: true })
  const link = { through: true, refused: 0 }
  await page.routeWebSocket(/\/api\/v1\/events$/, (socket) => {
    if (link.through) return socket.connectToServer()
    link.refused++
    void socket.close()
  })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  return { page, link }
}

/** Rolls back to revision 1 from the page's History, with the page cut off from then on. */
async function rollBackAndGetCutOff(page: Page, link: { through: boolean }) {
  const rows = await openHistory(page)
  await rows.last().getByRole('button').click()
  link.through = false
  await page.getByRole('dialog', { name: 'Revision 1' }).getByRole('button', { name: 'Roll back to revision 1' }).click()
}

test('a page the change cuts off confirms nothing, other pages can only wait, and the rollback reverts', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const { page, link } = await phoneThatCanBeCutOff(testbed)

  await rollBackAndGetCutOff(page, link)

  // It tries to reach the appliance again, more than once, and gets nowhere: nothing is confirmed.
  await expect.poll(() => link.refused).toBeGreaterThanOrEqual(2)
  const { status, body } = await testbed.get('/api/v1/changesets/pending')
  expect(status).toBe(200)
  expect(await groupOf(testbed, TABLET)).toBe('untrusted')
  // Another page shows no way to roll back while the change is pending.
  const other = await onHome(testbed)
  await (await openHistory(other)).last().getByRole('button').click()
  await expect(other.getByRole('dialog', { name: 'Revision 1' }).getByRole('button', { name: 'Roll back · waits for the pending change' })).toBeDisabled()

  await testbed.sim('clock', (body as Window).status.deadline)

  await expect.poll(() => newest(testbed)).toBe('Reverted revision 3: nobody confirmed it')
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
})

test('a page that comes back while the change it made is pending confirms it as it loads', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const { page, link } = await phoneThatCanBeCutOff(testbed)
  await rollBackAndGetCutOff(page, link)
  await expect.poll(() => link.refused).toBeGreaterThanOrEqual(1)
  expect((await testbed.get('/api/v1/changesets/pending')).status).toBe(200)

  // The page leaves, and comes back in the same tab once the appliance can be reached again.
  await page.goto('about:blank')
  link.through = true
  await page.goto('/')

  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  expect(await newest(testbed)).toBe('Rolled back to revision 1')
  await expect(page.getByRole('alert')).toBeHidden()
})
