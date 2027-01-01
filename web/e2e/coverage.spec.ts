// The Wi-Fi's coverage on the floor plans (#421), on a phone that is on an access point's Wi-Fi: the owner
// taps Measure, taps the plan where they stand, waits until it says so, and has a heatmap of each access
// point the phone heard. What a signal at a place is, and the colours between, are the unit tests'
// (src/pages/network/coverage.test.ts); what counts as measured the core's (crates/core/src/measuring.rs).
import type { Page } from '@playwright/test'
import { png } from './png'
import { expect, test, type Testbed } from './testbed'

const PHONE = '02:00:00:00:00:01'
const ROUTER = '02:00:00:00:00:42'
const ATTIC_AP = '02:00:00:00:00:23'
const MEASURED = { timeout: 20_000 }

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
/** What fills the screen while a place is measured. */
const screenOf = (page: Page) => page.getByRole('dialog', { name: 'Measuring' })
/** Waits until the place the phone stands at is done, and goes on to the next. */
async function finish(page: Page) {
  await expect(screenOf(page).getByRole('status')).toHaveText('Done. You can move.', MEASURED)
  await button(page, 'Next place').click()
  await expect(screenOf(page)).toHaveCount(0)
}
const heats = (page: Page, n: number) => expect(page.locator('canvas')).toHaveAttribute('data-heat', String(n))

/** An appliance with an OpenWrt access point on a floor plan, and a phone on the Network tab, not on its Wi-Fi yet. */
async function home(testbed: Testbed) {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('openwrt', ROUTER, '--port', '2', '--wifi-router')
  await testbed.activate()
  const id = await testbed.trust('Router 00:42')
  await expect.poll(async () => (await testbed.request('POST', `/api/v1/infrastructure/${id}/adopt`, {})).status, MEASURED).toBe(202)
  await testbed.device(PHONE, 'phone', 'home')
  const page = await testbed.phone({ signedIn: true, device: PHONE })
  await page.goto('/#network')
  await expect(button(page, 'Arrange')).toBeVisible()
  await expect(button(page, 'Wi-Fi coverage')).toHaveCount(0)
  await button(page, 'Arrange').click()
  await page.getByLabel('Add floor plan').setInputFiles({ name: 'ground.png', mimeType: 'image/png', buffer: png(800, 600, () => [235, 235, 235]) })
  await expect(page.getByRole('button', { name: 'Floor plan 1' })).toBeVisible()
  await button(page, 'Done').click()
  return { page, id }
}

/** The same with the access point placed in the middle of the plan, measured at one place. */
async function measuredHome(testbed: Testbed) {
  const { page, id } = await home(testbed)
  await button(page, 'Wi-Fi coverage').waitFor()
  const place = { item: { kind: 'infrastructure', id }, plan: 'plan-1', x: 0.5, y: 0.5 }
  expect((await testbed.request('PATCH', '/api/v1/floor-plans', { spec: { places: [place] } })).status).toBe(200)
  await testbed.sim('lease', PHONE, '--on', ROUTER)
  await testbed.sim('hears', PHONE, `${ROUTER}/5=-48`)
  await button(page, 'Wi-Fi coverage').click()
  await button(page, 'Measure').click()
  const says = page.getByRole('region', { name: 'Coverage' }).getByRole('status')
  await expect(says).toHaveText('Tap where you stand.', { timeout: 60_000 })
  const canvas = (await page.locator('canvas').boundingBox())!
  await page.mouse.click(canvas.x + canvas.width / 2 - 70, canvas.y + canvas.height / 2 - 130)
  await finish(page)
  await button(page, 'Done').click()
  await button(page, 'Done').click()
  return { page, id }
}

test('a phone measures the Wi-Fi place by place, and each access point it heard has a heatmap', async ({ testbed }) => {
  test.setTimeout(120_000)
  const { page } = await home(testbed)
  await testbed.sim('snmp', 'access-point', '127.0.3.11', ATTIC_AP, '--name', 'attic-ap', '--model', 'Example AP-2', '--port', '3')
  await testbed.trust('attic-ap')

  await button(page, 'Wi-Fi coverage').click()
  await expect(page.getByRole('heading', { name: 'Coverage' })).toBeVisible()
  await heats(page, 0)
  await button(page, 'Measure').click()
  const card = page.getByRole('region', { name: 'Coverage' })
  const says = card.getByRole('status')
  await expect(says).toHaveText(/^Join .+ near Router 00:42\.$/, { timeout: 60_000 })

  // On its Wi-Fi, it hears both of the router's bands. The other access point has none that is known.
  await testbed.sim('lease', PHONE, '--on', ROUTER, '--signal', '-52')
  await testbed.sim('hears', PHONE, `${ROUTER}/5=-48`, `${ROUTER}/2.4=-41`)
  await expect(says).toHaveText('Tap where you stand.', MEASURED)
  const canvas = (await page.locator('canvas').boundingBox())!
  const middle = { x: canvas.x + canvas.width / 2, y: canvas.y + canvas.height / 2 - 130 }
  await page.mouse.click(middle.x - 70, middle.y)
  const measuring = screenOf(page)
  await expect(measuring.getByRole('status')).toHaveText('Hold still.')
  await expect(measuring.getByRole('timer')).toHaveText(/^(30|2\d)$/)
  await expect(measuring.getByRole('status')).toHaveText('Done. You can move.', MEASURED)
  const row = (name: string) => measuring.getByRole('listitem').filter({ hasText: name })
  await expect(row('Router 00:42')).toContainText('5 GHz · −48 dBm')
  await expect(row('attic-ap')).toContainText('Not measured')
  await finish(page)
  await expect(says).toHaveText('Tap where you stand.')
  await heats(page, 1)

  // One tapped by mistake is measured nowhere.
  await page.mouse.click(middle.x, middle.y)
  await expect(measuring.getByRole('status')).toHaveText('Hold still.')
  await button(page, 'Cancel').click()
  await expect(measuring).toHaveCount(0)
  await expect(page.getByRole('list', { name: 'Measured places' }).getByRole('listitem')).toHaveCount(1)

  await testbed.sim('hears', PHONE, `${ROUTER}/5=-66`, `${ROUTER}/2.4=-57`)
  await page.mouse.click(middle.x + 70, middle.y)
  await finish(page)
  await button(page, 'Done').click()
  await expect(page.getByRole('button', { name: 'Place 2: −66 dBm' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Place 1: −48 dBm' })).toBeVisible()

  // Each access point has its own, and one that wasn't measured has none.
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: 'attic-ap' }).click()
  await expect(card.getByRole('button', { name: 'attic-ap' })).toHaveAttribute('aria-pressed', 'true')
  await heats(page, 0)
  await expect(page.getByRole('button', { name: 'Place 1: not measured' })).toBeVisible()
  // Measuring shows every place again, whichever was looked at.
  await button(page, 'Measure').click()
  await expect(page.getByRole('button', { name: 'Place 1: −48 dBm' })).toBeVisible()
  await button(page, 'Done').click()
  await button(page, 'Best').click()
  await heats(page, 1)
  await button(page, '2.4 GHz').click()
  const place = page.getByRole('button', { name: 'Place 1: −41 dBm' })
  await place.click()
  const sheet = page.getByRole('dialog', { name: 'Measured place' })
  await expect(sheet.getByRole('listitem').filter({ hasText: 'attic-ap' })).toContainText('Not measured')
  await sheet.getByRole('button', { name: 'Remove', exact: true }).click()
  await expect(place).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Place 1: −57 dBm' })).toBeVisible()

  // Start over removes the rest, once that is sure.
  await button(page, 'Measure').click()
  await button(page, 'Start over').click()
  await page.getByRole('alertdialog', { name: 'Remove all measured places?' }).getByRole('button', { name: 'Remove' }).click()
  await heats(page, 0)
  await expect(button(page, 'Start over')).toHaveCount(0)
})

test('an access point placed elsewhere keeps its measurements when only the map was wrong, and loses them when it moved', async ({ testbed }) => {
  test.setTimeout(120_000)
  const { page, id } = await measuredHome(testbed)
  const measurements = async () => ((await testbed.get('/api/v1/floor-plans')).body as FloorPlans).status.measurements.length
  /** Drags the access point so far across the plan, and taps Done. */
  const move = async (by: number) => {
    await button(page, 'Arrange').click()
    const at = await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: 'Router 00:42' }).evaluate((el) => {
      const m = (el as unknown as SVGGElement).getScreenCTM()!
      return { x: m.e, y: m.f }
    })
    await page.mouse.move(at.x, at.y)
    await page.mouse.down()
    await page.mouse.move(at.x + by, at.y, { steps: 5 })
    await page.mouse.up()
    await button(page, 'Done').click()
  }
  const asks = page.getByRole('alertdialog', { name: 'Did you move Router 00:42 in the house?' })

  await move(90)
  await asks.getByRole('button', { name: 'Cancel' }).click()
  await expect(button(page, 'Cancel')).toBeVisible()
  await button(page, 'Done').click()
  await asks.getByRole('button', { name: 'No, I corrected the map' }).click()
  await expect(button(page, 'Arrange')).toBeVisible()
  expect(await measurements()).toBe(1)

  await move(-90)
  await asks.getByRole('button', { name: 'Yes, it moved' }).click()
  await expect(button(page, 'Arrange')).toBeVisible()
  expect(await measurements()).toBe(0)
  const { spec } = (await testbed.get('/api/v1/floor-plans')).body as FloorPlans
  expect(spec.places.find((p) => p.item.id === id)!.x).toBeLessThan(0.5)
})

type FloorPlans = { spec: { places: { item: { id?: string }; x: number }[] }; status: { measurements: unknown[] } }
