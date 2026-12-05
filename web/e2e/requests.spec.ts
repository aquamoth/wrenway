// What a control that sends a request does when the router can't be reached, at phone width, on the
// switches and access points step of first boot (docs/design/interaction.md: Requests). While the
// banner says the page can't reach the router, the control is grayed out and does nothing, so nothing
// waits in the browser to act once the link is back. A request that isn't answered within the client's
// time limit is abandoned: the refusal strip says so, and the page never acts on an answer that comes
// later. A request on its way shows in the control that sent it.
//
// The core is frozen (SIGSTOP), as when a cable is pulled: connections stay open, and what the
// browser sends waits in the kernel until it is thawed. A write the page gave up meanwhile reaches the
// core then, past the deadline the page gave it, and the core refuses it: the router doesn't change.
import type { Page } from '@playwright/test'
import type { Setup } from '../src/api/client'
import { expect, test, type Testbed } from './testbed'

const LOST = "Can't reach the router · reconnecting…"
const STEP = 'Switches and access points'

/** A signed-in phone on the switches and access points step, as the owner is once the password is saved. */
async function onTheStep(testbed: Testbed): Promise<Page> {
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: STEP })).toBeVisible()
  // The browser's pointer rests mid-screen, not over a note, where it would keep it.
  await page.mouse.move(200, 400)
  return page
}

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })

/** The step the appliance's setup is on. */
async function step(testbed: Testbed) {
  return ((await testbed.get('/api/v1/setup')).body as Setup).spec.step
}

test('while the banner says the router can\'t be reached, Next is grayed out, does nothing, and nothing is sent once it is back', async ({ testbed }) => {
  test.skip(process.platform === 'win32', 'the core is frozen with SIGSTOP, which Windows has not')
  await testbed.start()
  const page = await onTheStep(testbed)
  const next = button(page, 'Next')
  await expect(next).toBeEnabled()

  testbed.freezeCore()
  await expect(page.getByRole('status')).toHaveText(LOST, { timeout: 6_000 })

  await expect(next).toBeDisabled()
  await expect(next).toHaveAccessibleDescription("Can't reach the router")
  await expect(page.getByRole('button', { name: 'Back', exact: true })).toBeDisabled()
  // A tap all the same, past Playwright's own wait for an enabled button.
  await next.click({ force: true })
  await expect(next).not.toHaveAttribute('aria-busy')

  testbed.thawCore()
  await expect(page.getByRole('status')).toHaveText('✅ Connected again', { timeout: 10_000 })
  await expect(next).toBeEnabled()
  // Nothing was left waiting to act: the appliance's step didn't move, and the page is where it was.
  await page.waitForTimeout(1_000)
  expect(await step(testbed)).toBe('scan')
  await expect(page.getByRole('heading', { name: STEP })).toBeVisible()
})

test('a request the core doesn\'t answer in time is given up with a message, and once the core has it, it is refused as too late and changes nothing', { tag: '@timing' }, async ({ testbed }) => {
  test.skip(process.platform === 'win32', 'the core is frozen with SIGSTOP, which Windows has not')
  await testbed.start()
  const page = await onTheStep(testbed)
  const heading = page.getByRole('heading', { name: STEP })

  // Frozen just as Next is tapped: the page hasn't missed the heartbeat yet, so Next still sends.
  testbed.freezeCore()
  await button(page, 'Next').click()
  await expect(button(page, 'Next'), 'it shows its request is on its way').toHaveAttribute('aria-busy', 'true')

  const alert = page.getByRole('alert')
  await expect(alert).toHaveText("Couldn't reach the router. Try again.", { timeout: 12_000 })
  await expect(button(page, 'Next')).not.toHaveAttribute('aria-busy')
  await expect(heading).toBeVisible()

  // Thawed, the core reads the request that waited in the kernel for it, past its deadline: it refuses
  // it, and the appliance's step stays where it was. The page never hears the answer, and stays too.
  testbed.thawCore()
  await expect(page.getByRole('status')).toHaveText('✅ Connected again', { timeout: 10_000 })
  await page.waitForTimeout(2_000)
  expect(await step(testbed), 'the router didn\'t move on').toBe('scan')
  expect(testbed.coreLog(), 'the core had it, and refused it').toMatch(/refused a write that arrived \d+ ms after its deadline: PATCH \/api\/v1\/setup/)
  await expect(heading).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toHaveCount(0)
})

test('a tapped action shows its request is on its way until it is answered', async ({ testbed }) => {
  await testbed.start()
  const page = await onTheStep(testbed)
  // The appliance takes a moment to answer, as one far away or busy does.
  let answer = () => {}
  const answered = new Promise<void>((resolve) => (answer = resolve))
  let sent = 0
  await page.route('**/api/v1/setup', async (route) => {
    if (route.request().method() !== 'PATCH') return route.continue()
    sent += 1
    await answered
    await route.continue()
  })
  const next = button(page, 'Next')
  const box = await next.boundingBox()

  await next.click()

  await expect(next).toHaveAttribute('aria-busy', 'true')
  await expect(next.locator('[data-spinner]')).toBeVisible()
  expect(await next.boundingBox(), 'the button keeps its size: nothing moves').toEqual(box)
  // A second tap while it waits sends nothing more.
  await next.click()
  answer()

  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await expect(page.locator('[data-spinner]')).toHaveCount(0)
  expect(sent).toBe(1)
  expect(await step(testbed)).toBe('devices')
})
