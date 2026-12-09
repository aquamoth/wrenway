// The banner at phone width when the page loses the appliance: once its live socket has been down for
// about two seconds, the strip at the top says it can't reach the router and is reconnecting, without
// moving anything; once the socket is back it says "Connected again" for a few seconds. A shorter
// blip shows nothing. While it lasts it wins over a confirm window's banner. It shows on first boot's
// pages too, and a link that goes silent without closing the socket, as when a cable is pulled, shows
// it as well: the appliance's heartbeat stops. A page that can't get the router back for about 30
// seconds, as after a reset, offers to reload.
import type { Page, WebSocketRoute } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const LOST = "Can't reach the router · reconnecting…"

/**
 * A signed-in phone on the Home tab, a way to drop the live socket it has now, and how many times it
 * has connected.
 */
async function onHome(testbed: Testbed): Promise<{ page: Page; drop: () => Promise<void>; connections: () => number }> {
  const page = await testbed.phone({ signedIn: true })
  let socket: WebSocketRoute | undefined
  let connections = 0
  await page.routeWebSocket(/\/api\/v1\/events$/, (ws) => {
    socket = ws
    connections++
    ws.connectToServer()
  })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  return { page, drop: async () => socket?.close(), connections: () => connections }
}

test('when the core stops the banner says the router can\'t be reached after two seconds, and once it is back that it is connected again', { tag: '@timing' }, async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const { page } = await onHome(testbed)
  const status = page.getByRole('status')
  const heading = page.getByRole('heading', { name: 'Home', level: 1 })
  const before = await heading.boundingBox()

  await testbed.stopCore()
  await page.waitForTimeout(1_000)
  await expect(status, 'not at once: a blip shows nothing').toBeEmpty()
  await expect(status).toHaveText(LOST, { timeout: 3_000 })
  expect(await heading.boundingBox(), 'the banner moves nothing under it').toEqual(before)

  await testbed.startCore()
  await expect(status).toHaveText('✅ Connected again')
  await expect(status).toBeEmpty({ timeout: 5_000 })
  expect(await heading.boundingBox()).toEqual(before)
})

test('a live socket that drops and is back at once shows nothing', { tag: '@timing' }, async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const { page, drop, connections } = await onHome(testbed)
  expect(connections()).toBe(1)

  await drop()
  await expect.poll(connections, 'it reconnects').toBe(2)
  await page.waitForTimeout(3_000)

  await expect(page.getByRole('status')).toBeEmpty()
})

test('while the page can\'t reach the router, that wins over the confirm window\'s banner', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  // A pending change keeps its window open while this page's own probes are refused.
  const page = await testbed.phone({ signedIn: true })
  const link = { through: true }
  await page.routeWebSocket(/\/api\/v1\/events$/, (ws) => {
    if (link.through) return ws.connectToServer()
    void ws.close()
  })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  link.through = false
  expect((await testbed.request('POST', '/api/v1/revisions/1/rollback')).status).toBe(201)
  await expect(page.getByRole('alert')).toContainText('Rolled back to revision 1')

  await testbed.stopCore()

  await expect(page.getByRole('status')).toHaveText(LOST, { timeout: 3_000 })
  await expect(page.getByRole('alert')).toBeHidden()
})

test('on first boot too the banner says the router can\'t be reached, over the wizard\'s top row without moving it', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  const heading = page.getByRole('heading', { name: 'Admin password', level: 1 })
  await expect(heading).toBeVisible()
  // The step has slid in.
  await page.waitForFunction(() => document.getAnimations().length === 0)
  const back = page.getByRole('button', { name: 'Back', exact: true })
  const before = { heading: await heading.boundingBox(), back: await back.boundingBox() }
  const status = page.getByRole('status')

  await testbed.stopCore()
  await expect(status).toHaveText(LOST, { timeout: 3_000 })

  expect({ heading: await heading.boundingBox(), back: await back.boundingBox() }, 'the banner moves nothing under it').toEqual(before)
  const strip = await status.locator(':scope > div').boundingBox()
  expect(strip!.y + strip!.height, 'it covers nothing: Back starts below it').toBeLessThanOrEqual(before.back!.y)

  await testbed.startCore()
  await expect(status).toHaveText('✅ Connected again')
  await expect(status).toBeEmpty({ timeout: 5_000 })
  await expect(heading).toBeVisible()
})

test('a link that goes silent without closing the socket shows the banner within seconds, and it recovers', { tag: '@timing' }, async ({ testbed }) => {
  test.skip(process.platform === 'win32', 'the core is frozen with SIGSTOP, which Windows has not')
  await testbed.start()
  await testbed.activate()
  // Straight to the core, not through Playwright's routing of the socket, which would carry the heartbeats.
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  // The browser's pointer rests mid-screen, not over the banner, where it would keep its note.
  await page.mouse.move(200, 400)
  const status = page.getByRole('status')

  // Frozen, the core keeps every connection open and sends nothing more, not even a heartbeat.
  testbed.freezeCore()
  const frozenAt = Date.now()
  await expect(status).toHaveText(LOST, { timeout: 6_000 })
  expect(Date.now() - frozenAt, 'not before the heartbeat was missed').toBeGreaterThanOrEqual(2_000)

  testbed.thawCore()
  await expect(status).toHaveText('✅ Connected again', { timeout: 10_000 })
  await expect(status).toBeEmpty({ timeout: 5_000 })
})

test('a page that can\'t get the router back for about 30 seconds offers to reload, as after a reset', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  // After a reset the appliance has a new certificate, and every socket this page opens fails on it.
  const page = await testbed.phone({ signedIn: true })
  const link = { through: true }
  await page.routeWebSocket(/\/api\/v1\/events$/, (ws) => {
    if (link.through) return ws.connectToServer()
    void ws.close()
  })
  // The page's clock is the test's, so half a minute passes at once.
  await page.clock.install()
  await page.goto('/')
  const heading = page.getByRole('heading', { name: 'Home', level: 1 })
  await expect(heading).toBeVisible()
  const before = await heading.boundingBox()
  const status = page.getByRole('status')
  const reload = status.getByRole('button', { name: 'Reload' })

  link.through = false
  await page.evaluate(() => ((window as { before?: boolean }).before = true))
  await testbed.restartCore()
  await expect(status).toHaveText(LOST, { timeout: 5_000 })
  await page.clock.fastForward(20_000)
  await expect(status, 'not yet: it may still come back by itself').toHaveText(LOST)

  await page.clock.fastForward(10_000)
  await expect(status).toHaveText("Can't reach the router Reload")
  expect(await heading.boundingBox(), 'the banner moves nothing under it').toEqual(before)

  // Reloaded, the page meets the appliance as it is now.
  link.through = true
  await reload.click()
  await expect(heading).toBeVisible()
  expect(await page.evaluate(() => (window as { before?: boolean }).before), 'the page was loaded again').toBeUndefined()
  await expect(status).toBeEmpty()
})
