// Rollback and the confirm window at phone width, on the simulator's clock. A revision's own sheet,
// opened from its row in History, rolls back to it: the appliance returns to that revision in every
// area, as a new revision, and the change is risky. It is pending for 90 seconds by the HAL's clock
// and reverts unless a signed-in page confirms it, which every page does by itself once a new
// connection of its own gets through to the appliance under the new state: any device that still
// reaches the management will do. Meanwhile every signed-in page shows a banner; a revert is a
// revision of its own, and every page hears it. To keep a window open, a test cuts its pages off
// (`cutOff`): their live sockets stay, but no new connection gets through.
//
// 2030-01-07 is a Monday. A fresh simulator tells UTC (the testbed starts it so).
import type { Page, WebSocketRoute } from '@playwright/test'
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

/**
 * A signed-in phone on the Home tab whose new connections get through only while `link.through`
 * says so: set it to false, and every new connection the page opens is closed at once, as if a change
 * had cut this browser off from the appliance; the live socket it has stays. `link.refused` counts
 * them.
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

/** A signed-in phone on the Home tab, cut off from new connections already: it confirms nothing. */
async function cutOff(testbed: Testbed) {
  const { page, link } = await phoneThatCanBeCutOff(testbed)
  link.through = false
  return { page, link }
}

/** Rolls back to revision `id` through the API, as a script would. Gives the window it opened. */
async function rollBackByScript(testbed: Testbed, id: string): Promise<Window> {
  const { status, body } = await testbed.request('POST', `/api/v1/revisions/${id}/rollback`)
  expect(status).toBe(201)
  return body as Window
}

test('rolling back from History hands the simulator that revision in every area, and the page confirms it by itself', { tag: '@timing' }, async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.request('PATCH', '/api/v1/groups/home', { spec: { name: 'Family' } })
  const page = await onHome(testbed)
  const rows = await openHistory(page)
  await expect(rows).toHaveText([/^Revision 3 Renamed access group "Home" to "Family"/, /^Revision 2 Moved device "tablet" to Home/, /^Revision 1 Activated/])
  await expect(rows.first().getByRole('button'), 'the newest is where the appliance is now').toHaveCount(0)

  await rows.last().getByRole('button').click()
  const sheet = page.getByRole('dialog', { name: 'Revision 1' })
  await sheet.getByRole('button', { name: 'Roll back to revision 1' }).click()
  await expect(sheet).toBeHidden()

  await expect(rows.first()).toHaveText(/^Revision 4 Rolled back to revision 1.* · root, web UI$/)
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('untrusted')
  expect(await throttled(testbed)).toEqual([TABLET])
  // Confirmed with no tap: the window is gone, and the banner says so in its place; a tap dismisses it.
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  await expect(page.getByRole('alert')).toBeHidden()
  await expect(page.getByRole('status')).toHaveText('✅ Confirmed: Rolled back to revision 1')
  await page.getByRole('status').getByRole('button').tap()
  await expect(page.getByRole('status')).toBeEmpty({ timeout: 1000 })

  // Long past the 90 seconds by the simulator's clock, nothing reverts. (The core handles the
  // simulator's reports in order, so once it lists the laptop it has handled the clock's too.)
  await testbed.sim('clock', '2030-01-07T12:10:00Z')
  await testbed.device('02:00:00:00:00:02', 'laptop')
  await expect(rows.first()).toHaveText(/^Revision 4 Rolled back to revision 1/)
  expect(await groupOf(testbed, TABLET)).toBe('untrusted')
})

test('once the page confirms a rollback the banner says so for a few seconds, and stays while the pointer is over it', { tag: '@timing' }, async ({ testbed }) => {
  test.setTimeout(60_000)
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await onHome(testbed)
  const rows = await openHistory(page)
  await rows.last().getByRole('button').click()
  await page.getByRole('dialog', { name: 'Revision 1' }).getByRole('button', { name: 'Roll back to revision 1' }).click()

  const outcome = page.getByRole('status')
  await expect(outcome).toHaveText('✅ Confirmed: Rolled back to revision 1')
  await page.waitForTimeout(2_000)
  await expect(outcome, 'still there two seconds on').toHaveText('✅ Confirmed: Rolled back to revision 1')

  // Held past its five seconds while the pointer is over it, and gone soon after it leaves.
  await outcome.getByRole('button').hover()
  await page.waitForTimeout(5_000)
  await expect(outcome, 'kept while hovered').toHaveText('✅ Confirmed: Rolled back to revision 1')
  await page.mouse.move(200, 600)
  await expect(outcome).toBeEmpty({ timeout: 4_000 })
})

test('with reduced motion the confirm window\'s outcome goes by itself, without moving anything', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await onHome(testbed)
  // The browser's pointer rests mid-screen, not at the top left, over the outcome, where it would keep it.
  await page.mouse.move(200, 400)
  await page.emulateMedia({ reducedMotion: 'reduce' })
  const card = page.getByRole('main').getByRole('button', { name: /^1 device/ })
  // No cable is in the internet port, so Home says so above the devices: measured once that is there.
  await expect(page.getByRole('main').getByRole('button', { name: /^The internet is down/ })).toBeVisible()
  const before = await card.boundingBox()

  await rollBackByScript(testbed, '1')

  const outcome = page.getByRole('status')
  await expect(outcome).toHaveText('✅ Confirmed: Rolled back to revision 1')
  expect(await card.boundingBox(), 'the outcome moves nothing under it').toEqual(before)
  await expect(outcome).toBeEmpty({ timeout: 7_000 })
})

/** The revert notice on `page`: red, in the notification bar, until someone taps its OK. */
const notice = (page: Page) => page.getByRole('alert').filter({ hasText: /^Reverted:/ })

test('while a change is pending every signed-in page shows the banner without moving anything, and with no confirm it reverts and every page shows the revert notice until one taps OK', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const [{ page }, { page: other }] = [await cutOff(testbed), await cutOff(testbed)]
  // A control above anything the rollback itself changes on the Home tab.
  const card = page.getByRole('main').getByRole('button', { name: /^1 device/ })
  // No cable is in the internet port, so Home says so above it: measured once that is there.
  await expect(page.getByRole('main').getByRole('button', { name: /^The internet is down/ })).toBeVisible()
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
    await expect(p.getByRole('alert')).toHaveText("Reverted: Rolled back to revision 1. It wasn't confirmed within 90 seconds.OK")
    await expect(p.getByRole('status'), 'no outcome beside it').toBeEmpty()
    const rows = await openHistory(p)
    await expect(rows.first()).toHaveText(/^Revision 4 Reverted revision 3: nobody confirmed it.* · the appliance$/)
  }
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
  expect(await throttled(testbed)).toEqual([])

  // It stays: it doesn't fade, and needs no hover.
  await page.waitForTimeout(7_000)
  await expect(notice(page)).toBeVisible()
  // A page that loads afterwards shows it too.
  const later = await onHome(testbed)
  await expect(notice(later)).toHaveText("Reverted: Rolled back to revision 1. It wasn't confirmed within 90 seconds.OK")
  await later.screenshot({ path: test.info().outputPath('revert-notice.png') })

  // OK on one page clears it on every page, for good.
  await notice(other).getByRole('button', { name: 'OK' }).tap()

  for (const p of [page, other, later]) await expect(notice(p)).toHaveCount(0)
  expect((await testbed.get('/api/v1/changesets/reverted')).status).toBe(404)
  await later.reload()
  await expect(later.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  await later.waitForTimeout(1_000)
  await expect(notice(later), 'it doesn\'t come back on a reload').toHaveCount(0)
})

test('the banner gives way to the revert notice as soon as the page hears of the revert, before it hears that the window closed', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  // The page's live socket, whose word that the window is gone waits in `held` while `holding` says
  // so; no other connection gets through, so the page confirms nothing.
  const page = await testbed.phone({ signedIn: true })
  const link = { socket: undefined as WebSocketRoute | undefined, holding: false, held: [] as string[] }
  await page.routeWebSocket(/\/api\/v1\/events$/, (socket) => {
    if (link.socket) return void socket.close()
    link.socket = socket
    socket.connectToServer().onMessage((message) => {
      const closed = typeof message === 'string' && /^\{"topic":"confirm_window","kind":"snapshot","items":\[\]/.test(message)
      if (link.holding && closed) link.held.push(message)
      else socket.send(message)
    })
  })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  const { status: { deadline } } = await rollBackByScript(testbed, '1')
  await expect(page.getByRole('alert')).toContainText('Rolled back to revision 1')

  link.holding = true
  await testbed.sim('clock', deadline)

  // The appliance says the window is gone after the revert and its notice.
  await expect.poll(() => link.held.length).toBe(1)
  const reverted = "Reverted: Rolled back to revision 1. It wasn't confirmed within 90 seconds.OK"
  await expect(page.getByRole('alert'), 'the notice alone, no banner beside it').toHaveText([reverted])
  for (const message of link.held) link.socket?.send(message)
  await expect(page.getByRole('alert')).toHaveText([reverted])
  await expect(page.getByRole('status'), 'no outcome beside it').toBeEmpty()
})

test('a change pending when the core stops is reverted when it starts, and the revert notice stays across restarts until OK', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const { page, link } = await cutOff(testbed)
  await rollBackByScript(testbed, '1')
  await expect(page.getByRole('alert')).toContainText('Rolled back to revision 1')

  await testbed.restartCore()
  link.through = true
  await page.reload()

  const rows = await openHistory(page)
  await expect(rows.first()).toHaveText(/^Revision 4 Reverted revision 3: the appliance restarted before it was confirmed/)
  await expect(page.getByRole('alert')).toHaveText("Reverted: Rolled back to revision 1. It wasn't confirmed within 90 seconds.OK")
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')

  // The core starts again: the notice is still there.
  await testbed.restartCore()
  await page.reload()
  await expect(notice(page)).toBeVisible()

  await notice(page).getByRole('button', { name: 'OK' }).tap()
  await expect(notice(page)).toHaveCount(0)
  await testbed.restartCore()
  expect((await testbed.get('/api/v1/changesets/reverted')).status, 'gone for good').toBe(404)
})

test('when the simulator reconnects it is handed the running revision again, and the open window keeps its time', async ({ testbed }) => {
  // On the computer's own clock, which a restarted simulator tells again.
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const { page } = await cutOff(testbed)
  const { status: { deadline } } = await rollBackByScript(testbed, '1')

  await testbed.restartSimulator()

  // The pending revision is the running one: every area again, and the alarm at the same deadline.
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('untrusted')
  expect(await throttled(testbed)).toEqual([TABLET])
  const wakeAt = (await areas(testbed)).alarm?.wake_at
  expect(wakeAt && new Date(wakeAt).getTime()).toBe(new Date(deadline).getTime())
  await expect(page.getByRole('alert')).toContainText(`Reverts at ${deadline.slice(11, 19)}`)

  await testbed.sim('clock', deadline)

  await expect(page.getByRole('alert'), 'the banner gives way to the revert notice').toHaveText(/^Reverted: Rolled back to revision 1\. /)
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
})

/** The summary of the newest revision, through the API. */
async function newest(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/revisions')
  return (body as { items: { status: { summary: string } }[] }).items[0].status.summary
}

/** Rolls back to revision 1 from the page's History, with the page cut off from then on. */
async function rollBackAndGetCutOff(page: Page, link: { through: boolean }) {
  const rows = await openHistory(page)
  await rows.last().getByRole('button').click()
  link.through = false
  await page.getByRole('dialog', { name: 'Revision 1' }).getByRole('button', { name: 'Roll back to revision 1' }).click()
}

test('a page the change cuts off confirms nothing, and the rollback reverts', async ({ testbed }) => {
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

  await testbed.sim('clock', (body as Window).status.deadline)

  await expect.poll(() => newest(testbed)).toBe('Reverted revision 3: nobody confirmed it')
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
})

test('a page that loads while a change is pending confirms it', async ({ testbed }) => {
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

/** The open confirm window, through the API. */
async function pending(testbed: Testbed): Promise<Window> {
  const { status, body } = await testbed.get('/api/v1/changesets/pending')
  expect(status).toBe(200)
  return body as Window
}

/** The name and the access group of the device `id`, through the API. */
async function device(testbed: Testbed, id: string) {
  const { body } = await testbed.get(`/api/v1/devices/${id}`)
  const { spec } = body as { spec: { name: string; group: string } }
  return [spec.name, spec.group]
}

test('a change made on a page while one is pending joins it: every page\'s banner names both and the later deadline until the window closes, and with no confirm both revert together', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const [{ page }, { page: other }] = [await cutOff(testbed), await cutOff(testbed)]
  const first = await rollBackByScript(testbed, '1')
  await expect(other.getByRole('alert')).toHaveText(`⚠️ Reverts at ${first.status.deadline.slice(11, 19)} unless confirmed: Rolled back to revision 1`)
  await testbed.sim('clock', '2030-01-07T12:01:00Z')

  // A rename, which isn't risky by itself, on one page's Devices tab.
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await expect(page.getByRole('heading', { name: 'Devices', level: 1 })).toBeVisible()
  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  const name = page.getByRole('dialog').getByRole('textbox', { name: 'Name' })
  await expect(name).toHaveValue('tablet')
  await name.fill('Kitchen tablet')
  await name.press('Enter')

  // The rename landed once the banner names it; then its deadline is what the API says.
  await expect(page.getByRole('alert')).toContainText('Renamed device "tablet" to "Kitchen tablet"')
  const window = await pending(testbed)
  const joined = `⚠️ 2 changes revert at ${window.status.deadline.slice(11, 19)} unless confirmed: Rolled back to revision 1, Renamed device "tablet" to "Kitchen tablet"`
  expect(window.id, 'the same window').toBe(first.id)
  expect(new Date(window.status.deadline).getTime(), '90 seconds from the rename').toBeGreaterThanOrEqual(new Date('2030-01-07T12:02:30Z').getTime())
  for (const p of [page, other]) {
    await expect(p.getByRole('alert')).toHaveText(joined)
  }
  expect(await device(testbed, tablet)).toEqual(['Kitchen tablet', 'untrusted'])

  // The rollback's own deadline passes, and the banner stays. (The core handles the simulator's
  // reports in order, so once it lists the laptop it has handled the clock's too.)
  await testbed.sim('clock', first.status.deadline)
  await testbed.device('02:00:00:00:00:02', 'laptop')
  for (const p of [page, other]) {
    await expect(p.getByRole('alert')).toHaveText(joined)
  }

  // Nobody confirms: the simulator's clock reaches the later deadline.
  await testbed.sim('clock', window.status.deadline)

  for (const p of [page, other]) {
    await expect(p.getByRole('alert'), 'both, in one notice').toHaveText(/^Reverted: Rolled back to revision 1, .+\. It wasn't confirmed within 90 seconds\.OK$/)
  }
  const rows = await openHistory(other)
  await expect(rows.first()).toHaveText(/^Revision 5 Reverted revisions 3 and 4: nobody confirmed them.* · the appliance$/)
  expect(await device(testbed, tablet)).toEqual(['tablet', 'home'])
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
})

test('a change a page made is confirmed by another device\'s page that reaches the appliance, though the change cut the first off', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const { page, link } = await phoneThatCanBeCutOff(testbed)
  const other = await onHome(testbed)

  // The page that rolls back is cut off by it; the other one still gets through.
  await rollBackAndGetCutOff(page, link)

  await expect.poll(() => newest(testbed)).toBe('Rolled back to revision 1')
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  for (const p of [page, other]) await expect(p.getByRole('alert')).toBeHidden()
  // Long past the deadline by the simulator's clock, nothing reverts: the appliance can still be managed.
  await testbed.sim('clock', '2030-01-07T12:10:00Z')
  await testbed.device('02:00:00:00:00:02', 'laptop')
  expect(await newest(testbed)).toBe('Rolled back to revision 1')
  expect(await groupOf(testbed, TABLET)).toBe('untrusted')
})

test('a change made by a script is confirmed by any signed-in page that reaches the appliance', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await onHome(testbed)

  await rollBackByScript(testbed, '1')

  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  await expect(page.getByRole('alert')).toBeHidden()
  await testbed.sim('clock', '2030-01-07T12:10:00Z')
  await testbed.device('02:00:00:00:00:02', 'laptop')
  expect(await newest(testbed)).toBe('Rolled back to revision 1')
})

test('a confirm that doesn\'t get through is tried again while the window is open, and confirms the change', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await onHome(testbed)
  // The page's first confirm is lost on the way, as when the link drops for a moment.
  let tries = 0
  await page.route('**/api/v1/changesets/pending/confirm', (route) => (++tries === 1 ? route.abort() : route.continue()))

  await rollBackByScript(testbed, '1')

  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  expect(tries).toBe(2)
  await testbed.sim('clock', '2030-01-07T12:10:00Z')
  await testbed.device('02:00:00:00:00:02', 'laptop')
  expect(await newest(testbed)).toBe('Rolled back to revision 1')
})

test('a page that can\'t reach the router at the deadline says, orange, that it reverts, until it is back: then it shows what happened', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await testbed.phone({ signedIn: true })
  const link = { through: true, socket: undefined as WebSocketRoute | undefined }
  await page.routeWebSocket(/\/api\/v1\/events$/, (socket) => {
    if (!link.through) return void socket.close()
    link.socket = socket
    socket.connectToServer()
  })
  // The page's clock is the test's, so the 90 seconds pass at once.
  await page.clock.install()
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  link.through = false
  const window = await rollBackByScript(testbed, '1')
  await expect(page.getByRole('alert')).toContainText('Rolled back to revision 1')

  // The page loses the router: nobody confirms from here.
  await link.socket?.close()
  await expect(page.getByRole('status')).toContainText("Can't reach the router")
  const expected = page.getByRole('alert').filter({ hasText: 'Not confirmed within 90 seconds.' })
  await page.clock.fastForward(85_000)
  await expect(expected, 'not before the deadline').toHaveCount(0)
  await page.clock.fastForward(5_000)
  await expect(expected).toHaveText('Not confirmed within 90 seconds. The router reverts the change.')
  await expect(notice(page), 'the router hasn\'t said so').toHaveCount(0)
  await page.screenshot({ path: test.info().outputPath('overdue-notice.png') })

  // Another page confirmed it after all, before the router's deadline.
  expect((await testbed.request('POST', '/api/v1/changesets/pending/confirm', { id: window.id })).status).toBe(204)
  link.through = true

  await expect(page.getByRole('status')).not.toContainText("Can't reach the router", { timeout: 15_000 })
  await expect(expected, 'gone once the page is back').toHaveCount(0)
  await expect(notice(page), 'nothing reverted').toHaveCount(0)
  expect(await newest(testbed)).toBe('Rolled back to revision 1')
})

test('a change joining between the probe and confirm requires a new connection', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device(TABLET, 'tablet', 'home')
  const { page, link } = await phoneThatCanBeCutOff(testbed)
  const proofs: string[] = []
  const confirm = '**/api/v1/changesets/pending/confirm'
  await page.route(confirm, async (route) => {
    proofs.push(route.request().postDataJSON().revision)
    if (proofs.length === 1) {
      link.through = false
      await testbed.request('PATCH', `/api/v1/devices/${tablet}`, { spec: { name: 'Desk' } })
    }
    await route.continue()
  })
  const stale = page.waitForResponse(confirm)
  await rollBackByScript(testbed, '1')
  expect((await stale).status()).toBe(409)
  await expect.poll(() => link.refused).toBeGreaterThan(0)
  expect((await testbed.get('/api/v1/changesets/pending')).status).toBe(200)
  link.through = true
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  expect(proofs).toEqual(['3', '4'])
})
