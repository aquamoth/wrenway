// What a control that sends a request does when the router can't be reached, at phone width, on the
// scan step of first boot (docs/design/interaction.md: Requests). While the banner says the page
// can't reach the router, the control is grayed out and does nothing, so nothing waits in the browser
// to act once the link is back. A request that isn't answered within the client's time limit is
// abandoned: the refusal strip says so, and the page never acts on an answer that comes later. A
// request on its way shows in the control that sent it.
//
// The core is frozen (SIGSTOP), as when a cable is pulled: connections stay open, and what the
// browser sends waits in the kernel until it is thawed. A write the page gave up meanwhile reaches the
// core then, past the deadline the page gave it, and the core refuses it: the router doesn't change.
import type { Page } from '@playwright/test'
import type { Setup } from '../src/api/client'
import { expect, test, type Testbed } from './testbed'

const LOST = "Can't reach the router · reconnecting…"

/** A signed-in phone on the scan step, as the owner is once the password is saved. */
async function onScanStep(testbed: Testbed): Promise<Page> {
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Scan your network' })).toBeVisible()
  // The browser's pointer rests mid-screen, not over a note, where it would keep it.
  await page.mouse.move(200, 400)
  return page
}

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })

/** The scans the appliance has run since it started. */
async function scans(testbed: Testbed) {
  return ((await testbed.get('/api/v1/jobs')).body as { items: unknown[] }).items
}

test('while the banner says the router can\'t be reached, Scan is grayed out, does nothing, and nothing runs once it is back', async ({ testbed }) => {
  test.skip(process.platform === 'win32', 'the core is frozen with SIGSTOP, which Windows has not')
  await testbed.start()
  const page = await onScanStep(testbed)
  const scan = button(page, 'Scan')
  await expect(scan).toBeEnabled()

  testbed.freezeCore()
  await expect(page.getByRole('status')).toHaveText(LOST, { timeout: 6_000 })

  await expect(scan).toBeDisabled()
  await expect(scan).toHaveAccessibleDescription("Can't reach the router")
  await expect(button(page, 'Skip')).toBeDisabled()
  await expect(page.getByRole('button', { name: 'Back', exact: true })).toBeDisabled()
  // A tap all the same, past Playwright's own wait for an enabled button.
  await scan.click({ force: true })
  await expect(scan).not.toHaveAttribute('aria-busy')

  testbed.thawCore()
  await expect(page.getByRole('status')).toHaveText('✅ Connected again', { timeout: 10_000 })
  await expect(scan).toBeEnabled()
  // Nothing was left waiting to act: the appliance ran no scan, and the page is where it was.
  await page.waitForTimeout(1_000)
  expect(await scans(testbed)).toEqual([])
  await expect(scan).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Scan your network' })).toBeVisible()
})

test('a request the core doesn\'t answer in time is given up with a message, and once the core has it, it is refused as too late and changes nothing', async ({ testbed }) => {
  test.skip(process.platform === 'win32', 'the core is frozen with SIGSTOP, which Windows has not')
  await testbed.start()
  const page = await onScanStep(testbed)
  const heading = page.getByRole('heading', { name: 'Scan your network' })

  // Frozen just as Skip is tapped: the page hasn't missed the heartbeat yet, so Skip still sends.
  testbed.freezeCore()
  await button(page, 'Skip').click()
  await expect(button(page, 'Skip'), 'it shows its request is on its way').toHaveAttribute('aria-busy', 'true')

  const alert = page.getByRole('alert')
  await expect(alert).toHaveText("Couldn't reach the router. Try again.", { timeout: 12_000 })
  await expect(button(page, 'Skip')).not.toHaveAttribute('aria-busy')
  await expect(heading).toBeVisible()

  // Thawed, the core reads the request that waited in the kernel for it, past its deadline: it refuses
  // it, and the appliance's step stays where it was. The page never hears the answer, and stays too.
  testbed.thawCore()
  await expect(page.getByRole('status')).toHaveText('✅ Connected again', { timeout: 10_000 })
  await page.waitForTimeout(2_000)
  expect(((await testbed.get('/api/v1/setup')).body as Setup).spec.step, 'the router didn\'t move on').toBe('scan')
  expect(testbed.coreLog(), 'the core had it, and refused it').toMatch(/refused a write that arrived \d+ ms after its deadline: PATCH \/api\/v1\/setup/)
  await expect(heading).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toHaveCount(0)
})

test('a tapped action shows its request is on its way until it is answered', async ({ testbed }) => {
  await testbed.start()
  const page = await onScanStep(testbed)
  // The appliance takes a moment to answer, as one far away or busy does.
  let answer = () => {}
  const answered = new Promise<void>((resolve) => (answer = resolve))
  await page.route('**/api/v1/infrastructure/scan', async (route) => {
    await answered
    await route.continue()
  })
  const scan = button(page, 'Scan')
  const box = await scan.boundingBox()

  await scan.click()

  await expect(scan).toHaveAttribute('aria-busy', 'true')
  await expect(scan.locator('[data-spinner]')).toBeVisible()
  expect(await scan.boundingBox(), 'the button keeps its size: nothing moves').toEqual(box)
  // A second tap while it waits sends nothing more.
  await scan.click()
  answer()

  await expect(button(page, 'Scan again')).toBeVisible()
  await expect(page.locator('[data-spinner]')).toHaveCount(0)
  expect(await scans(testbed)).toHaveLength(1)
})
