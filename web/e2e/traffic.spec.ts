// Traffic to and from the internet (#386, #387), at phone width: the Home tab's card and its sheet, a
// device's and a group's own, and each port's under the port panel. The simulator's devices use the
// internet as `wrenway-sim device-traffic` says, and the core counts it: read every 10 seconds, and
// every second while a chart is on the screen.
import type { Locator, Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const CONSOLE = '02:00:00:00:00:02'
/** A chart reads its first live figures within this: the watch and the reading after it. */
const SOON = { timeout: 15_000 }

/** An appliance with a tablet in Home and a console in Visitors, and a phone on the Home tab. */
async function home(testbed: Testbed): Promise<Page> {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.device(CONSOLE, 'console', 'visitors')
  await testbed.sim('device-traffic', TABLET, '20000000', '1000000')
  await testbed.sim('device-traffic', CONSOLE, '5000000', '3000000')
  // Read every second from now, so the first figures come soon.
  await testbed.request('POST', '/api/v1/traffic/watch', {})
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  return page
}
const card = (page: Page) => page.getByRole('button', { name: /^Traffic/ })
/** Opens the whole home's traffic. */
async function openTraffic(page: Page): Promise<Locator> {
  await card(page).click()
  return page.getByRole('dialog', { name: 'Traffic', exact: true })
}

test('the Home tab’s card says what the home downloads and uploads, and its sheet shows it live by access group (#386)', async ({ testbed }) => {
  const page = await home(testbed)
  await expect(card(page)).toContainText('Download 25 · Upload 4 Mbit/s', { timeout: 25_000 })

  const sheet = await openTraffic(page)
  await expect(sheet.getByRole('img', { name: 'Download now: 25 Mbit/s in all, Home 20, Visitors 5' })).toBeVisible(SOON)
  await sheet.getByRole('button', { name: 'Upload' }).first().click()
  const upload = sheet.getByRole('img', { name: 'Upload now: 4 Mbit/s in all, Home 1, Visitors 3' })
  await expect(upload).toBeVisible()

  // Live: it follows what the tablet does, within a few seconds.
  await testbed.sim('device-traffic', TABLET, '0', '6000000')
  await expect(sheet.getByRole('img', { name: 'Upload now: 9 Mbit/s in all, Home 6, Visitors 3' })).toBeVisible(SOON)

  // The keyboard reaches back in time, and the tip says what was then: by the minute, or in the last ten by the second.
  await sheet.getByRole('img', { name: /^Upload now/ }).press('ArrowLeft')
  await expect(sheet.getByText('in all').last()).toBeVisible()
  // One press goes a few pixels back and takes the nearest minute: the last one or the one before, as the chart moves.
  await expect(sheet.getByText(/^(Last minute|\d+ min ago)$/)).toBeVisible()
  await sheet.getByRole('button', { name: '10 min' }).click()
  await sheet.getByRole('img', { name: /^Upload now/ }).press('ArrowLeft')
  await expect(sheet.getByText(/^\d+ s ago$/)).toBeVisible()
})

test('nothing moves as the first figures arrive, nor as the speeds change (#386, #387)', async ({ testbed }) => {
  const page = await home(testbed)
  const height = async (of: Locator) => (await of.boundingBox())!.height
  // A page whose live figures and usage wait until they are let through.
  let send = () => {}
  const sent = new Promise<void>((resolve) => (send = resolve))
  await page.routeWebSocket(/\/api\/v1\/events$/, (socket) => {
    const server = socket.connectToServer()
    server.onMessage(async (message) => {
      if (String(message).includes('"topic":"traffic"')) await sent
      socket.send(message)
    })
  })
  await page.route(/\/api\/v1\/usage/, async (route) => (await sent, await route.continue()))
  await page.reload()
  await expect(card(page)).toBeVisible()
  await expect(card(page)).not.toContainText('Download')
  const cardWas = await height(card(page))
  const sheet = await openTraffic(page)
  const week = sheet.getByRole('heading', { name: /^A usual week/ })
  const weekWas = await height(week)
  send()
  await expect(week).toHaveText(/^A usual week in /)
  expect(await height(week)).toBe(weekWas)

  const visitors = sheet.locator('dl > div').filter({ hasText: 'Visitors' })
  const chart = (now: RegExp) => expect(sheet.getByRole('img', { name: now })).toBeVisible(SOON)
  await chart(/in all, Home 20, Visitors 5$/)
  const where = await visitors.boundingBox()
  await testbed.sim('device-traffic', TABLET, '1234000000', '1000000')
  await chart(/, Home 12\d\d, /)
  expect(await visitors.boundingBox()).toEqual(where)
  await testbed.sim('device-traffic', TABLET, '4000', '1000000')
  await chart(/, Home <0.01, /)
  expect(await visitors.boundingBox()).toEqual(where)
  await page.keyboard.press('Escape')
  await expect(card(page)).toContainText('Download')
  expect(await height(card(page))).toBe(cardWas)
})

test('a device’s sheet and its group’s have a Traffic row, which opens its own traffic (#386)', async ({ testbed }) => {
  const page = await home(testbed)
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await page.getByRole('button', { name: /^tablet/ }).click()
  const device = page.getByRole('dialog', { name: 'tablet', exact: true })
  await expect(device.getByRole('button', { name: /^Traffic/ })).toContainText('Download 20 · Upload 1 Mbit/s', { timeout: 25_000 })
  await device.getByRole('button', { name: /^Traffic/ }).click()
  const traffic = page.getByRole('dialog', { name: 'tablet’s traffic' })
  await expect(traffic.getByRole('img', { name: 'Now: Download 20 Mbit/s, Upload 1 Mbit/s' })).toBeVisible(SOON)
  await page.keyboard.press('Escape')
  await page.keyboard.press('Escape')

  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await page.getByRole('button', { name: /^Visitors/ }).first().click()
  await page.getByRole('dialog', { name: 'Visitors' }).getByRole('button', { name: /^Traffic/ }).click()
  await expect(page.getByRole('dialog', { name: 'Visitors’s traffic' }).getByRole('img', { name: 'Now: Download 5 Mbit/s, Upload 3 Mbit/s' })).toBeVisible(SOON)
})

test('the port panel shows the selected port’s traffic live: in and out, and the Internet’s as download and upload (#386)', async ({ testbed }) => {
  const page = await home(testbed)
  await testbed.sim('port-traffic', '1', '25000000', '4000000')
  await testbed.sim('port-traffic', '2', '3000000', '8000000')
  await page.goto('/#network')
  await page.reload()
  await page.getByRole('button', { name: 'Router', exact: true }).click()
  const ports = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Ports' })
  await expect(ports.getByRole('img', { name: 'Now: Download 25 Mbit/s, Upload 4 Mbit/s' })).toBeVisible(SOON)
  await ports.getByRole('button', { name: 'Port 2' }).click()
  await expect(ports.getByRole('img', { name: 'Now: In 3 Mbit/s, Out 8 Mbit/s' })).toBeVisible(SOON)
})

test('the usage says how much was used in a day, a month and a year, by group or one group’s alone, and what a usual week is (#387)', async ({ testbed }) => {
  const page = await home(testbed)
  // A reading or two: some megabytes.
  await expect(card(page)).toContainText('Download 25', { timeout: 25_000 })
  const usage = (await openTraffic(page)).getByRole('region', { name: 'Usage' })
  const sum = usage.getByText(/MB so far$/)
  await expect(sum).toBeVisible()
  // The highest speed is by ten seconds at a time: asked again until there are.
  await expect(async () => {
    await usage.getByRole('button', { name: 'Month' }).click()
    await expect(usage.getByText(/^Highest 25 Mbit\/s down, 4 Mbit\/s up$/)).toBeVisible({ timeout: 1000 })
  }).toPass({ timeout: 20_000 })
  const today = await usage.getByRole('heading', { level: 3 }).first().textContent()
  expect(today).toMatch(/^[A-Z][a-z]+ \d{4}$/)
  await expect(usage.getByRole('button', { name: 'Earlier' })).toBeDisabled()
  await expect(usage.getByRole('button', { name: 'Later' })).toBeDisabled()

  // The year's one bar opens its month, and the month's its day, with its hours.
  await usage.getByRole('button', { name: 'Year' }).click()
  await expect(usage.getByRole('heading', { level: 3 }).first()).toHaveText(/^\d{4}$/)
  await usage.getByRole('button', { name: `${today} so far` }).click()
  await expect(usage.getByRole('heading', { level: 3 }).first()).toHaveText(today!)
  await usage.getByRole('button', { name: /\d{4} so far: / }).press('Enter')
  await expect(usage.getByRole('button', { name: 'Day' })).toHaveAttribute('aria-pressed', 'true')
  await expect(usage.getByRole('img', { name: /^\d\d:00–\d\d:00 so far: [\d.]+ MB$/ })).toBeVisible()

  // Visitors' alone is less than everyone's.
  const amount = async () => Number.parseFloat((await sum.textContent())!)
  const all = await amount()
  await usage.getByRole('group', { name: 'Access groups' }).getByRole('button', { name: 'Visitors' }).click()
  await expect.poll(amount).toBeLessThan(all)
  await usage.getByRole('group', { name: 'Which way' }).getByRole('button', { name: 'Upload' }).click()
  await expect(usage.getByText('Highest 3 Mbit/s')).toBeVisible()

  // No whole hour is counted yet; the arrow keys go from cell to cell.
  const week = usage.getByRole('group', { name: /^A usual week in / })
  await week.getByRole('img', { name: /^A usual day, 00:00–01:00/ }).focus()
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('ArrowRight')
  await expect(week.getByRole('img', { name: 'Mondays, 01:00–02:00: Not counted yet' })).toBeFocused()
})

test('on the narrowest phone, what a device downloads and uploads is on one line, and stays where it is (#386)', async ({ testbed }) => {
  const page = await home(testbed)
  await page.setViewportSize({ width: 360, height: 780 })
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await page.getByRole('button', { name: /^tablet/ }).click()
  await page.getByRole('dialog', { name: 'tablet', exact: true }).getByRole('button', { name: /^Traffic/ }).click()
  const traffic = page.getByRole('dialog', { name: 'tablet’s traffic' })
  await expect(traffic.getByRole('img', { name: 'Now: Download 20 Mbit/s, Upload 1 Mbit/s' })).toBeVisible(SOON)
  const [download, upload] = [traffic.locator('dt', { hasText: 'Download' }), traffic.locator('dt', { hasText: 'Upload' })]
  const where = (await upload.boundingBox())!
  expect(where.y).toBe((await download.boundingBox())!.y)
  await testbed.sim('device-traffic', TABLET, '1234000000', '4000')
  await expect(traffic.getByRole('img', { name: /^Now: Download 12\d\d Mbit\/s, Upload <0.01 Mbit\/s$/ })).toBeVisible(SOON)
  expect(await upload.boundingBox()).toEqual(where)
})

test('a finger that scrolls from a bar leaves no tip behind (#387)', async ({ testbed }) => {
  const page = await home(testbed)
  await expect(card(page)).toContainText('Download 25', { timeout: 25_000 })
  const usage = (await openTraffic(page)).getByRole('region', { name: 'Usage' })
  const bar = usage.getByRole('button', { name: /\d{4} so far: / })
  await bar.scrollIntoViewIfNeeded()
  const { x, y, width, height } = (await bar.boundingBox())!
  const at = { x: x + width / 2, y: y + height / 2 }
  const tip = usage.getByText('in all').first()
  const touch = await page.context().newCDPSession(page)
  const finger = (type: 'touchStart' | 'touchMove' | 'touchEnd', by = 0) => touch.send('Input.dispatchTouchEvent', { type, touchPoints: type === 'touchEnd' ? [] : [{ x: at.x, y: at.y - by }] })
  await finger('touchStart')
  await expect(tip).toBeVisible()
  for (let by = 10; by <= 120; by += 10) await finger('touchMove', by)
  await finger('touchEnd')
  await expect(tip).toBeHidden()
})

test('quick taps on Earlier and Later each go one period on, whatever is answered yet (#387)', async ({ testbed }) => {
  const page = await home(testbed)
  // A router that has counted for years, and is slow to answer.
  await page.addInitScript(() => {
    const fetched = window.fetch
    window.fetch = async (...asked) => {
      const answer = await fetched(...asked)
      if (!answer.url.includes('/api/v1/usage') || !answer.ok) return answer
      const usage = await answer.json()
      await new Promise((resolve) => setTimeout(resolve, 400))
      return Response.json({ ...usage, counted_since: '2015-01-01' })
    }
  })
  await page.reload()
  const usage = (await openTraffic(page)).getByRole('region', { name: 'Usage' })
  const shown = usage.getByRole('heading', { level: 3 }).first()
  await expect(shown).toHaveText(/^[A-Z][a-z]+ \d{4}$/)
  const now = (await shown.textContent())!
  const back = new Date(`1 ${now} UTC`)
  back.setUTCMonth(back.getUTCMonth() - 3)
  const tap = async (name: string) => {
    for (let n = 0; n < 3; n++) await usage.getByRole('button', { name }).click()
  }
  await tap('Earlier')
  await expect(shown).toHaveText(back.toLocaleString('en-GB', { month: 'long', year: 'numeric', timeZone: 'UTC' }))
  await tap('Later')
  await expect(shown).toHaveText(now)
  await expect(usage.getByRole('button', { name: 'Later' })).toBeDisabled()
})
