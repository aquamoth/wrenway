// The banner at phone width when the page loses the appliance: once its live socket has been down for
// about two seconds, the strip at the top says it can't reach the router and is reconnecting, without
// moving anything; once the socket is back it says "Connected again" for a few seconds. A shorter
// blip shows nothing. While it lasts it wins over a confirm window's banner.
import type { Page, WebSocketRoute } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const LOST = "🔌 Can't reach the router · reconnecting…"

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

test('when the core stops the banner says the router can\'t be reached after two seconds, and once it is back that it is connected again', async ({ testbed }) => {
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

test('a live socket that drops and is back at once shows nothing', async ({ testbed }) => {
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
