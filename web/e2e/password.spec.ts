// The admin password step of first boot, at phone width: the suggestion, saving it, which signs
// this browser in, and the wizard resuming where it was after a restart of the core. It comes after
// the welcome and the check page; a fresh appliance opens on the welcome.
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test } from './testbed'

/** Opens the wizard on a fresh appliance and goes on past the check, as the owner does. */
async function toPasswordStep(page: Page) {
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await expect(page.getByRole('heading', { name: 'Admin password' })).toBeVisible()
}

test('the password page suggests a strong password, shown and edited in place, for a password manager to save under root', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()

  await toPasswordStep(page)

  const field = page.getByLabel('Admin password')
  await expect(field).toHaveAttribute('type', 'text')
  await expect(field).toHaveAttribute('autocomplete', 'new-password')
  expect((await field.inputValue()).length).toBeGreaterThanOrEqual(12)
  const username = page.locator('input[autocomplete="username"]')
  await expect(username).toHaveValue('root')
  await expect(username).toBeHidden()
  // No "Set up with an AI agent" in this build.
  await expect(page.getByText(/\bAI\b|agent/i)).toHaveCount(0)

  // Edited in place. Next says what it needs while the password is too short.
  await field.fill('too-short')
  await expect(page.getByRole('button', { name: 'Next · needs 12 characters' })).toBeDisabled()
  await field.fill('my-own-password-123')
  await expect(field).toHaveValue('my-own-password-123')
  await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeEnabled()
})

test('a password of the owner’s own is masked as they type it, unless they show it, and New password shows a suggestion again', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await toPasswordStep(page)
  const field = page.getByLabel('Admin password')
  await expect(field).toHaveAttribute('type', 'text')

  // Typing into the suggestion makes it the owner's own: masked from the first key.
  await field.press('End')
  await field.pressSequentially('x')
  await expect(field).toHaveAttribute('type', 'password')
  await field.fill('')
  await field.pressSequentially('my-own-')
  await expect(field).toHaveAttribute('type', 'password')

  // Showing it is their choice, and it stays shown while they type on.
  await page.getByRole('button', { name: 'Show password' }).click()
  await expect(field).toHaveAttribute('type', 'text')
  await field.press('End')
  await field.pressSequentially('password-123')
  await expect(field).toHaveValue('my-own-password-123')
  await expect(field).toHaveAttribute('type', 'text')

  // A fresh suggestion shows, and the next edit masks it again: clearing it, too.
  await page.getByRole('button', { name: 'Hide password' }).click()
  await page.getByRole('button', { name: 'New password' }).click()
  await expect(field).toHaveAttribute('type', 'text')
  expect((await field.inputValue()).length).toBeGreaterThanOrEqual(12)
  await field.fill('')
  await expect(field).toHaveAttribute('type', 'password')
})

test('the whole of the longest suggestion shows on a narrow phone', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.setViewportSize({ width: 360, height: 780 })
  await toPasswordStep(page)
  const field = page.getByLabel('Admin password')

  // Four words of six letters and a four-digit number: as long as a suggestion gets.
  await field.fill('meadow-window-mitten-walrus-8888')
  await page.getByRole('button', { name: 'Show password' }).click()
  await expect(field).toHaveAttribute('type', 'text')

  expect(await field.evaluate((input: HTMLInputElement) => input.scrollWidth <= input.clientWidth)).toBe(true)
})

test('New password suggests another, Copy copies it, and the icon button hides and shows it', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: testbed.url })
  await toPasswordStep(page)
  const field = page.getByLabel('Admin password')
  const first = await field.inputValue()

  await page.getByRole('button', { name: 'New password' }).click()
  await expect(field).not.toHaveValue(first)
  expect((await field.inputValue()).length).toBeGreaterThanOrEqual(12)

  await page.getByRole('button', { name: 'Copy' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(await field.inputValue())

  await page.getByRole('button', { name: 'Hide password' }).click()
  await expect(field).toHaveAttribute('type', 'password')
  await page.getByRole('button', { name: 'Show password' }).click()
  await expect(field).toHaveAttribute('type', 'text')
})

test('saving the password signs this browser in with a cookie that is HttpOnly, Secure and SameSite=Strict, and closes the API to everyone else', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await toPasswordStep(page)
  expect((await testbed.get('/api/v1/devices')).status).toBe(200)

  await page.getByRole('button', { name: 'Next', exact: true }).click()

  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  expect(await page.context().cookies()).toEqual([
    expect.objectContaining({ name: '__Host-wrenway-session', httpOnly: true, secure: true, sameSite: 'Strict' }),
  ])
  expect(await page.evaluate(async () => (await fetch('/api/v1/devices')).status)).toBe(200)
  expect((await testbed.get('/api/v1/devices')).status).toBe(401)
})

test('after a restart of the core the wizard resumes at its step, the session is still signed in, and the password signs in another browser', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await toPasswordStep(page)
  const password = await page.getByLabel('Admin password').inputValue()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

  // Another browser has no session: it gets the sign-in page, which takes only the password.
  const other = await testbed.phone()
  await other.goto('/')
  await expect(other.getByRole('heading', { name: 'Sign in' })).toBeVisible()
  const field = other.getByLabel('Admin password')
  await expect(field).toHaveAttribute('autocomplete', 'current-password')
  await expect(other.locator('input[autocomplete="username"]')).toHaveValue('root')
  await field.fill('not-the-password-0')
  await other.getByRole('button', { name: 'Sign in' }).click()
  await expect(field).toHaveAttribute('aria-invalid', 'true')
  await expect(other.getByRole('alert'), 'and says so over the screen').toHaveText('Incorrect admin password.')
  await field.fill(password)
  await other.getByRole('button', { name: 'Sign in' }).click()
  await expect(other.getByRole('heading', { name: 'Your network' })).toBeVisible()
})

test('Back and Forward move the wizard, it resumes where it was, and the password step changes the password', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  // The welcome is the first step: nothing to go back to, and nowhere visited to go forward to.
  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Back' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Forward' })).toHaveCount(0)
  await page.getByRole('button', { name: 'Set up' }).click()
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Forward' })).toHaveCount(0)

  await page.getByRole('button', { name: 'Back' }).click()

  await expect(page.getByRole('heading', { name: 'Admin password' })).toBeVisible()
  await page.reload()
  await expect(page.getByRole('heading', { name: 'Admin password' })).toBeVisible()
  // Back to the check, which still works once the password exists, and Forward again.
  await page.getByRole('button', { name: 'Back' }).click()
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await expect(page.getByText('No internet cable')).toBeVisible()
  await page.getByRole('button', { name: 'Forward' }).click()
  await expect(page.getByRole('heading', { name: 'Admin password' })).toBeVisible()
  await page.getByRole('button', { name: 'Forward' }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

  // Back on the password step, the saved password isn't shown again; a new one replaces it.
  await page.getByRole('button', { name: 'Back' }).click()
  const field = page.getByLabel('Admin password')
  await expect(field).toHaveValue('')
  await page.getByRole('button', { name: 'New password' }).click()
  const changed = await field.inputValue()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

  const other = await testbed.phone()
  await other.goto('/')
  await other.getByLabel('Admin password').fill(changed)
  await other.getByRole('button', { name: 'Sign in' }).click()
  await expect(other.getByRole('heading', { name: 'Your network' })).toBeVisible()
})

test('a test can open a phone that is signed in already', async ({ testbed }) => {
  await testbed.start()
  await testbed.savePassword()

  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  // Signed in, so no sign-in page: the wizard, where the appliance keeps it.
  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
  expect((await testbed.get('/api/v1/setup')).status).toBe(200)
  expect(await page.evaluate(async () => (await fetch('/api/v1/devices')).status)).toBe(200)
})

test('the check page stays live once the password is saved, with no reload', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  // Its live updates opened before the password existed, so without the session cookie.
  await toPasswordStep(page)
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

  // One step at a time: a second Back pressed before the first has landed can be lost.
  await page.getByRole('button', { name: 'Back' }).click()
  await expect(page.getByRole('heading', { name: 'Admin password' })).toBeVisible()
  await page.getByRole('button', { name: 'Back' }).click()
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await testbed.sim('upstream', '2', '--internet')

  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
  await expect(page.getByRole('button', { name: 'Next', exact: true })).toBeVisible()
})

test.describe('in a browser in New York', () => {
  test.use({ timeZone: 'America/New_York' })

  test('saving the password sends the browser’s time zone, without asking, and schedules are told in it from then on', async ({ testbed }) => {
    await testbed.start()
    await testbed.sim('clock', '2030-01-07T12:00:00Z')
    const page = await testbed.phone()
    await toPasswordStep(page)
    await expect(page.getByText(/time zone/i)).toHaveCount(0)

    await page.getByLabel('Admin password').fill(PASSWORD)
    await page.getByRole('button', { name: 'Next', exact: true }).click()
    await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

    // The box runs on UTC: 21:00 in New York is 02:00 UTC.
    await testbed.signIn()
    const days = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday']
    const spec = { name: 'Bedtime', groups: ['home'], blocks: [{ days, start: '21:00', end: '07:00' }] }
    const { status, body } = await testbed.request('POST', '/api/v1/schedules', { spec })
    expect(status).toBe(201)
    expect((body as { status: { next: { start: string } } }).status.next.start).toBe('2030-01-07T21:00:00-05:00')
    const { alarm } = JSON.parse(await testbed.sim('show')) as { alarm: { wake_at: string } }
    expect(alarm.wake_at).toBe('2030-01-08T02:00:00Z')
  })
})

test("a browser whose time zone the router doesn't know saves the password all the same, and setup's last page asks for the zone", async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.addInitScript(() => {
    const told = Intl.DateTimeFormat.prototype.resolvedOptions
    Intl.DateTimeFormat.prototype.resolvedOptions = function () {
      return { ...told.call(this), timeZone: 'Atlantis/Lost' }
    }
  })
  await toPasswordStep(page)
  await page.getByLabel('Admin password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Ready' })).toBeVisible()
  const zone = page.getByLabel('Time zone')
  await expect(zone).toHaveValue('')
  await expect(zone.locator('option:checked')).toHaveText('Choose a time zone')
  await page.screenshot({ path: test.info().outputPath('time-zone-unknown.png') })

  await zone.selectOption('Asia/Kolkata')

  await testbed.signIn()
  await expect.poll(async () => ((await testbed.get('/api/v1/system/time-zone')).body as { spec: unknown }).spec).toEqual({ name: 'Asia/Kolkata' })
  await expect(zone, 'it stays, to be put right').toHaveValue('Asia/Kolkata')
})

test('a sign-in the router refuses for another reason than the password says the router\'s words, and leaves the field as it is', async ({ testbed }) => {
  await testbed.start()
  await testbed.savePassword()
  const page = await testbed.phone()
  // The router answers an error of its own, not a wrong password.
  await page.route('**/api/v1/accounts/*/sessions', (route) =>
    route.fulfill({ status: 500, contentType: 'application/json', body: JSON.stringify({ code: 'internal', message: 'The router could not start a session.' }) }),
  )
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible()
  const field = page.getByLabel('Admin password')
  await field.fill(PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()

  await expect(page.getByRole('alert')).toHaveText('The router could not start a session.')
  await expect(field, 'the password may be right').toHaveAttribute('aria-invalid', 'false')
})
