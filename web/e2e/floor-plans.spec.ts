// The home's floor plans behind the network map (#419): the owner taps Arrange, adds an image, and
// moves, turns, resizes and removes it; drags items to where they are; and saves it all with Done or
// drops it with Cancel. Each plan is on a level of the home, lined up with the one below (#519). What is placed on a plan stays on the same spot of it, on every screen, also as
// the focus bends the map. The images are made here, never a real home's. How places are worked out is
// the unit tests' (src/pages/network/plans.test.ts, layout.test.ts), what the appliance takes and keeps
// the core's API tests' (crates/core/tests/api/floor_plans.rs).
import type { Locator, Page } from '@playwright/test'
import { png } from './png'
import { expect, test, type Testbed } from './testbed'

const DESKTOP = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

type Pt = { x: number; y: number }

/** Where the middle of the plan's red mark is, as a part of the image's width and height. */
const MARK: Pt = { x: 0.75, y: 0.3 }

/** A floor plan, 800 by 600: pale blue, with a red square 160 across round MARK. */
const floorPlan = () => png(800, 600, (x, y) => (Math.abs(x - MARK.x * 800) < 80 && Math.abs(y - MARK.y * 600) < 80 ? [220, 0, 0] : [200, 220, 255]))

const map = (page: Page) => page.getByRole('list', { name: 'Network' })
const device = (page: Page, name: string) => map(page).getByRole('button', { name: new RegExp(`^${name} `) })
const plan = (page: Page, n = 1) => page.getByRole('button', { name: `Floor plan ${n}` })
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const fisheye = (page: Page) => button(page, 'Fisheye')
const drawn = (page: Page, n: number) => expect(page.locator('canvas')).toHaveAttribute('data-drawn', String(n))

async function box(locator: Locator) {
  return (await locator.boundingBox())!
}

/** Where a device's icon is on the page: `size` its half width as drawn. */
async function icon(page: Page, name: string): Promise<Pt & { size: number }> {
  return map(page).getByRole('button', { name: new RegExp(`^${name}`) }).evaluate((el) => {
    const m = (el as unknown as SVGGElement).getScreenCTM()!
    return { x: m.e, y: m.f, size: 19 * m.a }
  })
}

/** Where the middle of the red mark is on the page, on a plan turned `turns` quarters. */
async function mark(page: Page, turns = 0): Promise<Pt> {
  const { x, y, width, height } = await box(plan(page))
  const part = [MARK, { x: 1 - MARK.y, y: MARK.x }][turns]
  return { x: x + part.x * width, y: y + part.y * height }
}

async function drag(page: Page, from: Pt, to: Pt) {
  await page.mouse.move(from.x, from.y)
  await page.mouse.down()
  await page.mouse.move((from.x + to.x) / 2, (from.y + to.y) / 2, { steps: 4 })
  await page.mouse.move(to.x, to.y, { steps: 4 })
  await page.mouse.up()
}

/** Which of `points` of the page are red now, as the screen shows them. */
async function red(page: Page, points: Pt[]): Promise<boolean[]> {
  const shot = [...(await page.screenshot())]
  return page.evaluate(
    async ({ shot, points }) => {
      const image = await createImageBitmap(new Blob([new Uint8Array(shot)]))
      const context = new OffscreenCanvas(image.width, image.height).getContext('2d')!
      context.drawImage(image, 0, 0)
      const k = image.width / window.innerWidth
      return points.map((p) => {
        const [r, g, b] = context.getImageData(Math.round(p.x * k), Math.round(p.y * k), 1, 1).data
        return r > 180 && g < 110 && b < 110
      })
    },
    { shot, points },
  )
}

/** The device is on the red mark of the plan: red on both sides of its icon, and well beside it no more. */
async function expectOnMark(page: Page, name: string) {
  await expect
    .poll(async () => {
      const at = await icon(page, name)
      return red(page, [-1.5 * at.size, 1.5 * at.size, -95, 95].map((d) => ({ x: at.x + d, y: at.y })))
    })
    .toEqual([true, true, false, false])
}

async function networkTab(testbed: Testbed, viewport?: { width: number; height: number }): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  if (viewport) await page.setViewportSize(viewport)
  await page.goto('/#network')
  await expect(device(page, 'desktop')).toBeVisible()
  return page
}

/** An appliance with a desktop and a laptop on it. */
async function home(testbed: Testbed) {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.device(DESKTOP, 'desktop', 'home')
  await testbed.sim('lease', DESKTOP, '--port', '2')
  await testbed.device(LAPTOP, 'laptop', 'home')
  await testbed.sim('lease', LAPTOP, '--port', '3')
}

/** Adds the plan, the `n`th there. */
async function addPlan(page: Page, n = 1) {
  await page.getByLabel('Add floor plan').setInputFiles({ name: 'ground.png', mimeType: 'image/png', buffer: floorPlan() })
  await expect(plan(page, n)).toHaveAttribute('aria-pressed', 'true')
}

test('an item placed on a floor plan stays on its spot as the plan moves, turns and grows, on every screen', async ({ testbed }) => {
  // Two screens and every way to move a plan: 20 of the usual 30 seconds on CI's runner, when it isn't busy.
  test.slow()
  await home(testbed)
  const page = await networkTab(testbed)
  await button(page, 'Arrange').click()

  await addPlan(page)
  await drawn(page, 1)
  await drag(page, await icon(page, 'desktop'), await mark(page))
  await expectOnMark(page, 'desktop')

  // The plan, picked with a tap, moves with the finger, and takes the item along.
  const before = await icon(page, 'desktop')
  const at = await box(plan(page))
  await page.mouse.click(at.x + at.width * 0.2, at.y + at.height * 0.9)
  await expect(plan(page)).toHaveAttribute('aria-pressed', 'true')
  await drag(page, { x: at.x + at.width * 0.2, y: at.y + at.height * 0.9 }, { x: at.x + at.width * 0.2 + 40, y: at.y + at.height * 0.9 + 60 })
  const moved = await icon(page, 'desktop')
  expect([moved.x - before.x, moved.y - before.y].map(Math.round)).toEqual([40, 60])
  await button(page, 'Turn').click()
  await expect.poll(async () => { const b = await box(plan(page)); return b.height > b.width }).toBe(true)
  await expectOnMark(page, 'desktop')
  const small = await box(plan(page))
  const corner = await box(page.locator('[data-corner="0"]'))
  await drag(page, { x: corner.x + corner.width / 2, y: corner.y + corner.height / 2 }, { x: corner.x + corner.width / 2 - 40, y: corner.y + corner.height / 2 + 40 })
  expect((await box(plan(page))).width).not.toBeCloseTo(small.width, 0)
  const spot = await mark(page, 1)
  const now = await icon(page, 'desktop')
  expect(Math.hypot(now.x - spot.x, now.y - spot.y)).toBeLessThan(4)

  await button(page, 'Done').click()
  await expect(button(page, 'Arrange')).toBeVisible()
  await drawn(page, 1)
  await expectOnMark(page, 'desktop')
  await fisheye(page).click()
  await expectOnMark(page, 'desktop')

  // After a reload, and on a laptop's screen, bent by the focus wherever it is.
  await page.reload()
  await drawn(page, 1)
  await expectOnMark(page, 'desktop')
  const laptop = await networkTab(testbed, { width: 1200, height: 800 })
  await drawn(laptop, 1)
  await expectOnMark(laptop, 'desktop')
  await fisheye(laptop).click()
  await expectOnMark(laptop, 'desktop')
  // Dragged, the map stays where it is let go.
  const still = await icon(laptop, 'desktop')
  await drag(laptop, { x: 300, y: 300 }, { x: 420, y: 380 })
  await laptop.waitForTimeout(600)
  const off = await icon(laptop, 'desktop')
  expect(off.x - still.x).toBeGreaterThan(20)
  await expectOnMark(laptop, 'desktop')
  await laptop.mouse.move(600, 400)
  await laptop.keyboard.down('Control')
  await laptop.mouse.wheel(0, 300)
  await laptop.keyboard.up('Control')
  await expectOnMark(laptop, 'desktop')
})

test('over a floor plan the map is flat: it shows everything, keeps items on their spot and stays where it is let go; the fisheye can be turned on, and is remembered', async ({ testbed }) => {
  await home(testbed)
  const page = await networkTab(testbed)
  // Without a plan the map has the fisheye; turned off and on again, that is no choice for a map with one.
  await expect(fisheye(page)).toHaveAttribute('aria-pressed', 'true')
  await fisheye(page).click()
  await expect(fisheye(page)).toHaveAttribute('aria-pressed', 'false')
  await fisheye(page).click()
  await expect(fisheye(page)).toHaveAttribute('aria-pressed', 'true')
  await button(page, 'Arrange').click()
  await expect(fisheye(page)).toHaveCount(0)
  await addPlan(page)
  await drag(page, await icon(page, 'desktop'), await mark(page))
  await button(page, 'Done').click()
  await drawn(page, 1)

  await expect(fisheye(page)).toHaveAttribute('aria-pressed', 'false')
  await expectOnMark(page, 'desktop')
  const screen = page.viewportSize()!
  for (const name of ['Router', 'desktop', 'laptop']) {
    const at = await icon(page, name)
    expect(at.x - at.size, name).toBeGreaterThan(0)
    expect(at.x + at.size, name).toBeLessThan(screen.width)
  }

  // Dragged, the map moves with the finger all over, and stays.
  const before = [await icon(page, 'desktop'), await icon(page, 'Router')]
  await drag(page, { x: 60, y: 160 }, { x: 90, y: 200 })
  await page.waitForTimeout(600)
  const after = [await icon(page, 'desktop'), await icon(page, 'Router')]
  expect(after.map((p, i) => [p.x - before[i].x, p.y - before[i].y].map(Math.round))).toEqual([[30, 40], [30, 40]])
  // Zoomed, what is under the pointer stays there.
  await page.mouse.move(after[0].x, after[0].y)
  await page.keyboard.down('Control')
  await page.mouse.wheel(0, -300)
  await page.keyboard.up('Control')
  await expect.poll(async () => Math.abs((await icon(page, 'Router')).x - after[1].x)).toBeGreaterThan(5)
  const zoomed = await icon(page, 'desktop')
  expect(Math.hypot(zoomed.x - after[0].x, zoomed.y - after[0].y)).toBeLessThan(1)

  await fisheye(page).click()
  await expect(fisheye(page)).toHaveAttribute('aria-pressed', 'true')
  await page.reload()
  await drawn(page, 1)
  await expect(fisheye(page)).toHaveAttribute('aria-pressed', 'true')
  // The router, selected, is in the middle again.
  await expect.poll(async () => Math.round((await icon(page, 'Router')).x)).toBe(screen.width / 2)
  await expectOnMark(page, 'desktop')
})

test('a removed floor plan gives its items back, Unplace gives back one, and Cancel drops it all', async ({ testbed }) => {
  await home(testbed)
  const page = await networkTab(testbed)
  const places = async () => ((await testbed.get('/api/v1/floor-plans')).body as { spec: { plans: unknown[]; places: { item: { kind: string }; plan: string | null }[] } }).spec
  await expect(page.locator('canvas')).toHaveCount(0)
  await button(page, 'Arrange').click()
  await addPlan(page)
  await drag(page, await icon(page, 'desktop'), await mark(page))
  await button(page, 'Cancel').click()
  await expect(page.locator('canvas')).toHaveCount(0)
  expect(await places()).toEqual({ plans: [], places: [] })

  // The desktop on the first of two plans; the Internet beside them.
  await button(page, 'Arrange').click()
  await addPlan(page)
  await drag(page, await icon(page, 'desktop'), await mark(page))
  const first = await box(plan(page))
  await drag(page, await icon(page, 'Internet'), { x: first.x + 60, y: first.y - 60 })
  await addPlan(page, 2)
  await button(page, 'Done').click()
  await drawn(page, 2)
  const saved = await places()
  expect(saved.plans).toHaveLength(2)
  expect(saved.places.map((p) => [p.item.kind, p.plan])).toEqual([['device', 'plan-1'], ['internet', null]])

  await button(page, 'Arrange').click()
  await map(page).getByRole('button', { name: 'Internet' }).click()
  await button(page, 'Unplace').click()
  await expect(button(page, 'Unplace')).toHaveCount(0)
  await plan(page).press('Enter')
  await button(page, 'Remove').click()
  const sure = page.getByRole('alertdialog', { name: 'Remove the floor plan?' })
  await sure.getByRole('button', { name: 'Remove' }).click()
  await expect(plan(page, 2)).toHaveCount(0)
  await button(page, 'Done').click()
  await expect(button(page, 'Arrange')).toBeVisible()
  const left = await places()
  expect(left.plans).toHaveLength(1)
  expect(left.places).toEqual([])
})

test('a floor is lined up with a trace of the one towards the ground, and the map shows one level at a time', async ({ testbed }) => {
  await home(testbed)
  const page = await networkTab(testbed)
  const level = page.getByRole('group', { name: 'Level' })
  const on = (text: string) => expect(level.getByRole('status')).toHaveText(text)
  const trace = (n: number) => expect(page.locator('canvas')).toHaveAttribute('data-trace', String(n))
  const faint = async (name: string) => Number(await device(page, name).evaluate((el) => getComputedStyle(el.parentElement!).opacity)) < 1
  await expect(level).toHaveCount(0)
  await button(page, 'Arrange').click()
  await on('Ground')
  await addPlan(page)
  await trace(0)
  await drag(page, await icon(page, 'desktop'), await mark(page))

  // Two up, past a floor with no plan: lined up with the ground floor, right over it.
  await button(page, 'Up').click()
  await button(page, 'Up').click()
  await on('2')
  await expect(plan(page)).toHaveCount(0)
  await trace(1)
  expect(await faint('desktop')).toBe(true)
  await addPlan(page)
  await drawn(page, 1)
  await trace(1)
  const above = await plan(page).getAttribute('points')
  for (const way of ['Down', 'Down']) await button(page, way).click()
  await on('Ground')
  expect(await plan(page).getAttribute('points')).toBe(above)
  for (const way of ['Up', 'Up']) await button(page, way).click()
  // What is on the ground floor isn't taken hold of from here; what isn't placed can be.
  const still = await icon(page, 'desktop')
  await drag(page, await icon(page, 'laptop'), await mark(page))
  expect(Math.hypot((await icon(page, 'laptop')).x - still.x, (await icon(page, 'laptop')).y - still.y)).toBeLessThan(2)
  await button(page, 'Down').click()
  await on('1')
  await trace(1)
  await button(page, 'Done').click()
  await expect(button(page, 'Arrange')).toBeVisible()

  const { spec } = (await testbed.get('/api/v1/floor-plans')).body as { spec: { plans: { level: number }[]; places: { plan: string | null }[] } }
  expect(spec.plans.map((p) => p.level)).toEqual([0, 2])
  expect(spec.places.map((p) => p.plan)).toEqual(['plan-1', 'plan-2'])

  // The map goes past the floor with no plan, and nothing moves as it does.
  await page.reload()
  await drawn(page, 1)
  await on('Ground')
  expect([await faint('desktop'), await faint('laptop')]).toEqual([false, true])
  const before = await icon(page, 'desktop')
  await button(page, 'Up').click()
  await on('2')
  await expect(button(page, 'Up')).toBeDisabled()
  expect([await faint('desktop'), await faint('laptop')]).toEqual([true, false])
  const after = await icon(page, 'desktop')
  expect(Math.hypot(after.x - before.x, after.y - before.y)).toBeLessThan(1)
})

test('an image the appliance doesn’t take is refused in its words', async ({ testbed }) => {
  await home(testbed)
  const page = await networkTab(testbed)
  await button(page, 'Arrange').click()
  await page.getByLabel('Add floor plan').setInputFiles({ name: 'notes.png', mimeType: 'image/png', buffer: Buffer.from('not an image') })
  await expect(page.getByText('Choose a PNG, JPEG or WebP image.')).toBeVisible()
  await expect(plan(page)).toHaveCount(0)
})
