// The Wi-Fi step of first boot, at phone width. It is there only once there is Wi-Fi to configure:
// in this build, once an access point is trusted: one reached by cable from the moment the router
// finds it (#203), an extender once the owner trusts it on the Your network step. That brings in the household's Wi-Fi with a name and a password the appliance suggested and saved. Both
// are edited in place. Only unmanaged APs need manual configuration. Once the step has appeared it stays, going back and forth and after a restart of the core.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const heading = (page: Page, name: string) => page.getByRole('heading', { name })
/** A switch or an access point on the Your network step's map. */
const row = (page: Page, name: RegExp) => page.getByRole('list', { name: 'Network' }).getByRole('button', { name })
const field = (page: Page, name: string) => page.getByRole('textbox', { name, exact: true })

type Wifi = { spec: { name: string; password: string }; status: { access_points: string[] } }

/** The Wi-Fi as the appliance has it. */
async function wifi(testbed: Testbed): Promise<Wifi> {
  const { status, body } = await testbed.get('/api/v1/wifi')
  expect(status).toBe(200)
  return body as Wifi
}

/** How many bars the wizard's progress has: one per step it has. */
async function bars(page: Page): Promise<number> {
  return page.locator('[aria-hidden="true"] > span.rounded-full').count()
}

/** A signed-in phone on the Your network step, once the switch or access point `name` was heard. */
async function onTheStep(testbed: Testbed, name: string): Promise<Page> {
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(row(page, new RegExp(name))).toBeVisible()
  return page
}

/** A signed-in phone on the Your network step, once the attic access point was heard: reached by cable, it is trusted at once (#203). */
async function heard(testbed: Testbed): Promise<Page> {
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  return onTheStep(testbed, 'attic-ap')
}

test('with no access point the wizard has no Wi-Fi step: Next goes from Your network to the devices', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  const page = await onTheStep(testbed, 'hall-switch')
  expect(await bars(page)).toBe(6)

  await button(page, 'Next').click()

  await expect(heading(page, 'Your devices')).toBeVisible()
  expect((await testbed.get('/api/v1/wifi')).status).toBe(404)
})

test('an access point found by cable brings the Wi-Fi step in after the switches and access points, with a suggested name and password to set on it by hand', async ({ testbed }) => {
  await testbed.start()

  const page = await heard(testbed)

  await expect.poll(() => bars(page)).toBe(7)
  await button(page, 'Next').click()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  const suggested = (await wifi(testbed)).spec
  await expect(field(page, 'Wi-Fi name')).toHaveValue(suggested.name)
  await expect(field(page, 'Wi-Fi password')).toHaveValue(suggested.password)
  // Shown by default, as every generated value is, and marked for password managers to ignore.
  await expect(field(page, 'Wi-Fi password')).toHaveAttribute('type', 'text')
  await expect(field(page, 'Wi-Fi password')).toHaveAttribute('data-1p-ignore', 'true')
  await expect(page.getByText("Set the same Wi-Fi name and password on attic-ap by hand.")).toBeVisible()
  await expect(page.getByText(/channel/i)).toHaveCount(0)
  await expect(page.getByRole('combobox', { name: 'Country' }), 'a box with no radio of its own').toHaveCount(0)
  await button(page, 'Next').click()
  await expect(heading(page, 'Your devices')).toBeVisible()
  await button(page, 'Next').click()
  await expect(page.getByText('Home → Wi-Fi')).toBeVisible()
  await expect(page.getByText(/router’s setup Wi-Fi/)).toHaveCount(0)
})

test('the name and password are edited in place and saved, a password the appliance refuses holds Next, and both survive a restart', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await button(page, 'Next').click()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()

  await field(page, 'Wi-Fi name').fill('Attic Loft')
  await field(page, 'Wi-Fi name').press('Enter')
  await expect.poll(async () => (await wifi(testbed)).spec.name).toBe('Attic Loft')
  const password = field(page, 'Wi-Fi password')
  await password.fill('short')
  await password.press('Enter')

  await expect(button(page, 'Next · needs 8 to 63 characters')).toBeDisabled()
  await expect(password).toHaveAttribute('aria-invalid', 'true')
  expect((await wifi(testbed)).spec.password).not.toBe('short')
  await password.fill('pässword with accent')
  await password.press('Enter')
  await expect(button(page, 'Next · needs letters without accents')).toBeDisabled()
  await password.fill('our own long words')
  await password.press('Enter')
  await expect(button(page, 'Next')).toBeEnabled()
  await expect.poll(async () => (await wifi(testbed)).spec).toEqual({ name: 'Attic Loft', password: 'our own long words', on_screen: true, on_router: true })

  await testbed.restartCore()
  await page.reload()

  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  await expect(field(page, 'Wi-Fi name')).toHaveValue('Attic Loft')
  await expect(field(page, 'Wi-Fi password')).toHaveValue('our own long words')
})

test('New password asks the appliance for another suggestion and saves it', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await button(page, 'Next').click()
  const before = (await wifi(testbed)).spec

  await button(page, 'New password').click()

  await expect.poll(async () => (await wifi(testbed)).spec.password).not.toBe(before.password)
  const after = (await wifi(testbed)).spec
  await expect(field(page, 'Wi-Fi password')).toHaveValue(after.password)
  expect(after.name).toBe(before.name)
})

test('once it has appeared the Wi-Fi step stays, going back, with its access point in the Black hole, and after a restart', async ({ testbed }) => {
  await testbed.start()
  const page = await heard(testbed)
  await button(page, 'Next').click()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  const saved = (await wifi(testbed)).spec

  await button(page, 'Back').click()
  await expect(heading(page, 'Your network')).toBeVisible()
  await row(page, /attic-ap/).click()
  await button(page, 'Move to the Black hole').click()
  await expect(row(page, /attic-ap/)).toContainText('Black hole')
  await page.keyboard.press('Escape')
  await button(page, 'Forward').click()

  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  await expect(field(page, 'Wi-Fi name')).toHaveValue(saved.name)
  // The saved settings remain even with no serving access points.
  await expect(page.getByText("No access points are serving this Wi-Fi. Your settings will be saved.")).toBeVisible()
  await testbed.restartCore()
  await page.reload()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  await button(page, 'Back').click()
  await expect(heading(page, 'Your network')).toBeVisible()
  await button(page, 'Next').click()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  expect(await bars(page)).toBe(7)
})

test('a box whose own radio serves one network serves its setup Wi-Fi to a phone, which reaches the wizard, and Activate puts the household’s in its place (#272)', async ({ testbed }) => {
  // A bare board: one port, and a radio that serves one network at a time.
  const PHONE = '02:00:00:00:00:05'
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  const onTheRadio = async () => (JSON.parse(await testbed.sim('show')).wifi as { name: string | null } | null)?.name
  await expect.poll(onTheRadio, 'the setup Wi-Fi').toBeNull()

  await testbed.sim('join', PHONE)
  await testbed.device(PHONE, 'phone')
  const page = await testbed.phone({ device: PHONE })
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await expect(page.getByLabel('Admin password')).toBeVisible()

  const { spec } = await wifi(testbed)
  await testbed.activate()
  await expect.poll(onTheRadio, "the household's Wi-Fi").toBe(spec.name)
  expect((await testbed.get('/api/v1/changesets/pending')).status, 'confirmed').toBe(404)
})
