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
/** Waits until the place the phone stands at is done: the map is back by itself. */
async function finish(page: Page) {
  await expect(page.getByRole('region', { name: 'Coverage' }).getByRole('status')).toHaveText('Done. Tap the next place.', MEASURED)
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
  // The router has it a moment later.
  await expect.poll(async () => ((await testbed.get('/api/v1/floor-plans')).body as FloorPlans).spec.plans.length).toBe(1)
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
  await finish(page)
  const row = (name: string) => card.getByRole('listitem').filter({ hasText: name })
  await expect(row('Router 00:42')).toContainText('5 GHz · −48 dBm')
  await expect(row('attic-ap')).toContainText('Not measured')
  await heats(page, 1)

  // One tapped by mistake is measured nowhere.
  await page.mouse.click(middle.x, middle.y)
  await expect(measuring.getByRole('status')).toHaveText('Hold still.')
  await button(page, 'Cancel').click()
  await expect(measuring).toHaveCount(0)
  await expect(says).toHaveText('Tap where you stand.')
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

/** Where a phone is, in metres. */
type Phone = { x: number; y: number; z: number }
type Walker = { walker: { to: (goal: Partial<Phone>) => Promise<void>; loses: (lost: boolean) => void } }

/** Stands in for a phone's augmented reality (WebXR), which no desktop browser has, and walks with it. */
async function following(page: Page) {
  await page.addInitScript(() => {
    let lost = false
    // Where it goes from and to, and when. It is asked just as the page is told, so that a slow machine sees it walk too.
    let leg = { from: { x: 0, y: 0, z: 0 }, goal: { x: 0, y: 0, z: 0 }, began: 0, takes: 0 }
    const now = () => {
      const part = leg.takes && Math.min(1, (performance.now() - leg.began) / leg.takes)
      const along = (key: 'x' | 'y' | 'z') => leg.from[key] + (leg.goal[key] - leg.from[key]) * part
      return { x: along('x'), y: along('y'), z: along('z') }
    }
    const session = Object.assign(new EventTarget(), {
      updateRenderState: async () => {},
      requestReferenceSpace: async () => ({}),
      requestAnimationFrame: (then: (now: number, frame: unknown) => void) =>
        requestAnimationFrame((time) => {
          then(time, { getViewerPose: () => (lost ? null : { transform: { position: now(), orientation: { x: 0, y: 0, z: 0, w: 1 } }, emulatedPosition: false }) })
        }),
      end: async () => session.dispatchEvent(new Event('end')),
    })
    const xr = { isSessionSupported: async (mode: string) => mode === 'immersive-ar', requestSession: async () => session }
    Object.defineProperty(navigator, 'xr', { value: xr })
    const walker: Walker['walker'] = {
      /** Two metres a second. */
      to: async (to) => {
        const from = now()
        const goal = { ...from, ...to }
        leg = { from, goal, began: performance.now(), takes: 500 * Math.hypot(goal.x - from.x, goal.y - from.y, goal.z - from.z) }
        await new Promise((then) => setTimeout(then, leg.takes))
      },
      loses: (to) => void (lost = to),
    }
    Object.assign(window, { walker, XRWebGLLayer: class {} })
  })
  await page.reload()
  return {
    to: (goal: Partial<Phone>) => page.evaluate((goal) => (window as unknown as Walker).walker.to(goal), goal),
    loses: (lost: boolean) => page.evaluate((lost) => (window as unknown as Walker).walker.loses(lost), lost),
  }
}

test('a phone that the page can follow is placed by its owner, who can correct it, and measures as they walk, upstairs too', async ({ testbed }) => {
  test.setTimeout(120_000)
  const { page } = await home(testbed)
  const { spec } = (await testbed.get('/api/v1/floor-plans')).body as FloorPlans
  const upstairs = { ...spec.plans[0], id: 'plan-2', level: 1 }
  expect((await testbed.request('PATCH', '/api/v1/floor-plans', { spec: { plans: [...spec.plans, upstairs] } })).status).toBe(200)
  await testbed.sim('lease', PHONE, '--on', ROUTER, '--signal', '-52')
  await testbed.sim('hears', PHONE, `${ROUTER}/5=-48`, `${ROUTER}/2.4=-41`)
  const walker = await following(page)
  await button(page, 'Wi-Fi coverage').click()
  await button(page, 'Measure').click()
  const says = page.getByRole('region', { name: 'Coverage' }).getByRole('status')
  await expect(says).toHaveText('Tap where you stand.', { timeout: 60_000 })
  const canvas = (await page.locator('canvas').boundingBox())!
  const middle = { x: canvas.x + canvas.width / 2, y: canvas.y + canvas.height / 2 - 130 }
  /** Where two things on the map are drawn, which tells how it was moved and zoomed since. */
  const marks = () =>
    page.getByRole('list', { name: 'Network' }).evaluate((list) =>
      [...list.querySelectorAll('[role=button]')].slice(0, 2).map((el) => {
        const m = (el as SVGGElement).getScreenCTM()!
        return { x: m.e, y: m.f }
      }),
    )
  const first = await marks()
  /** Where the plan shows a point of the phone's: 20 pixels to the metre as it opens, the start left of the middle. */
  const at = async (x: number, z: number) => {
    const [a, b] = await marks()
    const zoom = Math.hypot(a.x - b.x, a.y - b.y) / Math.hypot(first[0].x - first[1].x, first[0].y - first[1].y)
    return { x: a.x + zoom * (middle.x - 80 + 20 * x - first[0].x), y: a.y + zoom * (middle.y + 20 * z - first[0].y), zoom }
  }
  const tap = async (x: number, z: number) => {
    const p = await at(x, z)
    await page.mouse.click(p.x, p.y)
  }
  const pin = page.getByRole('img', { name: 'Pin' })
  const pinned = async (x: number, z: number) => {
    const p = await at(x, z)
    return Math.hypot(middle.x - p.x, middle.y - p.y)
  }
  /** Says that the phone is there: the map slides under the pin. A click is of a whole pixel, which is three from near by. */
  const place = async (x: number, z: number) => {
    await tap(x, z)
    await expect(pin).toBeVisible()
    await expect.poll(() => pinned(x, z)).toBeLessThan(5)
    await button(page, 'I’m here').click()
  }
  const PIN = 'Drag the map so the pin is where you stand.'
  const you = page.getByRole('img', { name: 'You' })
  const isAt = async (x: number, z: number) => {
    await expect
      // The map is left alone for 5 seconds after it was moved, and a busy machine draws it once a second.
      .poll(async () => {
        const box = (await you.boundingBox())!
        const p = await at(x, z)
        // Somewhere in the middle, as the map goes along.
        if (Math.hypot(p.x - middle.x, p.y - middle.y) > canvas.width / 3) return Infinity
        return Math.hypot(box.x + box.width / 2 - p.x, box.y + box.height / 2 - p.y) / p.zoom
      }, { timeout: 20_000 })
      .toBeLessThan(3)
  }
  const places = async () => ((await testbed.get('/api/v1/floor-plans')).body as FloorPlans).status.measurements

  await button(page, 'Follow me as I walk').click()
  await expect(button(page, 'Follow me as I walk')).toHaveCount(0)
  await expect(says).toHaveText('Tap where you stand.')
  await expect(pin).toHaveCount(0)
  await place(0, 0)
  await expect(says).toHaveText('Walk 3 m.')
  await walker.to({ x: 4 })
  await expect(says).toHaveText(PIN)
  // From near by, and by dragging too.
  const from = await at(4, 0)
  expect(from.zoom).toBeGreaterThan(2)
  await page.mouse.move(middle.x + 60, middle.y + 150)
  await page.mouse.down()
  await page.mouse.move(middle.x + 60 + middle.x - from.x, middle.y + 150 + middle.y - from.y, { steps: 8 })
  await page.mouse.up()
  expect(await pinned(4, 0)).toBeLessThan(2)
  await button(page, 'I’m here').click()
  await expect(pin).toHaveCount(0)
  await expect(says).toHaveText('Walk slowly through every room.')
  await isAt(4, 0)
  await walker.to({ x: 8 })
  await isAt(8, 0)

  // They can say at any time that it is off, and change their mind.
  await button(page, 'Correct my place').click()
  await expect(says).toHaveText(PIN)
  await expect.poll(() => pinned(8, 0)).toBeLessThan(5)
  await button(page, 'Cancel').click()
  await expect(says).toHaveText('Walk slowly through every room.')
  await place(8, 2)
  await isAt(8, 2)
  await place(8, 0)
  await isAt(8, 0)
  await expect.poll(async () => (await places()).length, MEASURED).toBeGreaterThan(0)
  await walker.to({ z: 3 })
  await walker.to({ x: 2 })
  await expect.poll(async () => (await places()).length, MEASURED).toBeGreaterThan(1)
  await expect(screenOf(page)).toHaveCount(0)
  // Standing still is no new place.
  await page.waitForTimeout(3000)
  const before = (await places()).length
  await page.waitForTimeout(4000)
  expect((await places()).length).toBe(before)

  // Up the stairs.
  await walker.to({ y: 2.8, x: 4 })
  await expect(page.getByRole('group', { name: 'Level' }).getByRole('status')).toHaveText('1')
  await isAt(4, 3)
  await walker.to({ x: 7 })
  await expect.poll(async () => (await places()).filter((m) => m.spot.plan === 'plan-2').length, MEASURED).toBeGreaterThan(0)

  // Having lost track, it is placed anew.
  await walker.loses(true)
  await expect(says).toHaveText('Point the phone at a lit part of the room.')
  await page.waitForTimeout(1200)
  await walker.loses(false)
  await expect(says).toHaveText(PIN)
  await place(7, 3)
  await expect(says).toHaveText('Walk 2 m.')
  await walker.to({ x: 4 })
  await expect(says).toHaveText(PIN)
  await place(4, 3)
  await expect(says).toHaveText('Walk slowly through every room.')
  await walker.to({ x: 30 })
  await expect(says).toHaveText('Walk back onto the floor plan.')

  await button(page, 'Stop following').click()
  await expect(you).toHaveCount(0)
  await expect(button(page, 'Follow me as I walk')).toBeVisible()
  await expect(says).toHaveText('Tap where you stand.')
  await expect.poll(async () => (await at(0, 0)).zoom).toBeCloseTo(1, 2)
  await tap(0, 0)
  await expect(screenOf(page).getByRole('status')).toHaveText('Hold still.')
})

type FloorPlans = { spec: { plans: { id: string; level: number }[]; places: { item: { id?: string }; x: number }[] }; status: { measurements: { spot: { plan: string; x: number; y: number } }[] } }
