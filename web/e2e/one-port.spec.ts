// First boot on a box with one port and a radio that serves one network at a time (#278), as a bare
// board is, at phone width: the owner sets it up from a phone on its setup Wi-Fi. Its port is the
// internet's and its LAN side is its own radio, so the wizard has no Your network step, no step names
// a cable the box doesn't have, the Wi-Fi can't be kept off, and the Ready step says only how to hand
// over to the household Wi-Fi. The phone's page confirms the handover by itself once Activate has put
// the household Wi-Fi in place.
import type { Page } from '@playwright/test'
import { PASSWORD, expect, test, type Testbed } from './testbed'

const PHONE = '02:00:00:00:00:05'

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const heading = (page: Page, name: string) => page.getByRole('heading', { name })

/** How many bars the wizard's progress has: one per step it has. */
const bars = (page: Page) => page.locator('[aria-hidden="true"] > span.rounded-full').count()

/** The Wi-Fi the core last handed the box's own radio: `null` for the setup Wi-Fi. */
async function onTheRadio(testbed: Testbed): Promise<string | null | undefined> {
  return (JSON.parse(await testbed.sim('show')).wifi as { name: string | null } | null)?.name
}

/** Nothing on the page names a cable, a wired device or plugging one in. */
async function namesNoCable(page: Page) {
  await expect(page.getByText(/cable|wired|plug/i)).toHaveCount(0)
}

test('the whole wizard on a box with one port, from the setup Wi-Fi to the household Wi-Fi, which the phone confirms', async ({ testbed }) => {
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await expect.poll(() => onTheRadio(testbed), 'the setup Wi-Fi').toBeNull()
  await testbed.sim('join', PHONE)
  await testbed.device(PHONE, 'phone')
  const page = await testbed.phone({ device: PHONE })
  await page.goto('/')
  await button(page, 'Set up').click()

  // The check: the cable goes into the box's one port.
  await expect(heading(page, 'Checking your router')).toBeVisible()
  await expect(page.getByText('Plug the internet cable into port 1')).toBeVisible()
  await testbed.sim('upstream', '1', '--internet')
  await expect(page.getByText('Port 1 · Connected')).toBeVisible()
  await namesNoCable(page)
  await button(page, 'Next').click()

  // The password, then the Wi-Fi at once: nothing can be found on the LAN side.
  await expect(heading(page, 'Admin password')).toBeVisible()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await button(page, 'Next').click()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  expect(await bars(page), 'no Your network step').toBe(6)
  const name = await page.getByRole('textbox', { name: 'Wi-Fi name', exact: true }).inputValue()
  await expect(page.getByRole('switch')).toHaveCount(0)
  await expect(page.getByText(/keep wi-fi|wi-fi off|disable/i)).toHaveCount(0)
  await namesNoCable(page)
  await button(page, 'Next').click()

  await expect(heading(page, 'Your devices')).toBeVisible()
  await namesNoCable(page)
  await button(page, 'Next').click()

  // Ready says only how to hand over, in one line.
  await expect(heading(page, 'Ready')).toBeVisible()
  await expect(page.getByText(`After Activate, join the Wi-Fi ${name}, then come back to this page.`)).toBeVisible()
  await expect(page.getByText(/setup Wi-Fi|Home → Wi-Fi|90 seconds/)).toHaveCount(0)
  await namesNoCable(page)
  await button(page, 'Activate').click()

  // The household Wi-Fi takes the setup Wi-Fi's place; the phone joins it, and its page, back on the
  // router, confirms the handover by itself.
  await expect(page.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  await expect.poll(() => onTheRadio(testbed), 'the household Wi-Fi').toBe(name)
  await testbed.sim('join', PHONE)
  await testbed.signIn()
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status, 'confirmed by the phone').toBe(404)
  const [activated] = ((await testbed.get('/api/v1/revisions')).body as { items: { status: { summary: string } }[] }).items
  expect(activated.status.summary, 'kept, not reverted').toBe('Activated')
  expect(await onTheRadio(testbed)).toBe(name)
})

/** The phone's other hardware address, the one it uses on the household Wi-Fi (#300). */
const PHONE_ON_HOUSEHOLD = '02:00:00:00:00:06'

/** The wizard on the phone on the setup Wi-Fi, through to Ready. Gives the household Wi-Fi's name. */
async function toReady(testbed: Testbed, page: Page): Promise<string> {
  await page.goto('/')
  await button(page, 'Set up').click()
  await expect(heading(page, 'Checking your router')).toBeVisible()
  await testbed.sim('upstream', '1', '--internet')
  await expect(page.getByText('Port 1 · Connected')).toBeVisible()
  await button(page, 'Next').click()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await button(page, 'Next').click()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  const name = await page.getByRole('textbox', { name: 'Wi-Fi name', exact: true }).inputValue()
  await button(page, 'Next').click()
  await expect(heading(page, 'Your devices')).toBeVisible()
  await button(page, 'Next').click()
  await expect(heading(page, 'Ready')).toBeVisible()
  return name
}

test('after Activate the phone that lost the router is told to join the household Wi-Fi, and confirms from it under another hardware address', async ({ testbed }) => {
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await expect.poll(() => onTheRadio(testbed), 'the setup Wi-Fi').toBeNull()
  await testbed.sim('join', PHONE)
  await testbed.device(PHONE, 'phone')
  const page = await testbed.phone({ device: PHONE })
  const name = await toReady(testbed, page)
  // On the setup Wi-Fi's address this page never reaches the router again: it can't confirm.
  await page.route('**/api/v1/changesets/pending**', (route) => route.fulfill({ status: 503 }))
  // Activate's answer is lost with the setup Wi-Fi it would come back over: the router activates, and
  // the page hears only that over its live socket.
  await testbed.signIn()
  await page.route('**/api/v1/setup/activate', async (route) => {
    expect((await testbed.request('POST', '/api/v1/setup/activate', {})).status).toBe(201)
    await route.abort()
  })

  await button(page, 'Activate').click()

  // The daily view all the same, as the router says it is activated, never "Take over setup": nobody
  // drives setup any more.
  await expect(page.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  await expect(page.getByText(/Take over/)).toHaveCount(0)
  await expect(page.getByText(/Reverts at .* unless confirmed: Activated/)).toBeVisible()
  // At once, before the page has lost the router: the next step is to join the household Wi-Fi.
  await expect(page.getByRole('heading', { name: `Join ${name}` })).toBeVisible()
  // The setup Wi-Fi is gone: the page has lost the router, and the whole screen still says what to do:
  // the household Wi-Fi with its password to copy, and the time left, on a phone's width.
  const { password } = ((await testbed.get('/api/v1/wifi')).body as { spec: { password: string } }).spec
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: new URL(page.url()).origin })
  await page.setViewportSize({ width: 360, height: 780 })
  testbed.freezeCore()
  await expect(page.getByRole('heading', { name: `Join ${name}` })).toBeVisible({ timeout: 15_000 })
  await expect(page.getByText(password, { exact: true })).toBeVisible()
  await expect(page.getByText('Then come back to this page')).toBeVisible()
  const left = page.getByText(/^6:[0-3]\d left$/)
  await expect(left).toBeInViewport({ ratio: 1 })
  // It covers the page: the tabs at the bottom are under it.
  expect(await page.evaluate(() => document.elementFromPoint(180, 760)?.closest('nav'))).toBeNull()
  await button(page, 'Copy password').click()
  await expect(button(page, 'Copied')).toBeVisible()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(password)
  // Long enough for the page to count the router lost: silent for 5 s, then 2 s more
  // (api/live.ts, api/reach.ts). The screen stays, with no strip about reconnecting.
  await page.waitForTimeout(8_000)
  await expect(page.getByRole('heading', { name: `Join ${name}` })).toBeVisible()
  await expect(page.getByText(/reconnecting/)).toHaveCount(0)
  testbed.thawCore()
  // The page reaches the router again: the phone is back, and the screen gives way.
  await expect(page.getByRole('heading', { name: `Join ${name}` })).toHaveCount(0)

  // The phone joins the household Wi-Fi under its other hardware address, a new device, and its
  // browser, with the session that drove setup, comes back: one machine with the phone, which confirms.
  await testbed.sim('join', PHONE_ON_HOUSEHOLD)
  await testbed.device(PHONE_ON_HOUSEHOLD, 'phone')
  const { port } = JSON.parse(await testbed.sim('browse', PHONE_ON_HOUSEHOLD)) as { port: number }
  const back = await page.context().newPage()
  await back.goto(`https://router.local:${port}/`)
  await expect(back.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status, 'confirmed from the household Wi-Fi').toBe(404)
  await expect(back.getByText(/Take over/)).toHaveCount(0)
  const devices = ((await testbed.get('/api/v1/devices')).body as { items: { spec: { group: string }; status: { hardware_addresses: string[] } }[] }).items
  const phone = devices.find((d) => d.status.hardware_addresses.includes(PHONE))
  expect(phone?.status.hardware_addresses, 'one machine').toEqual([PHONE, PHONE_ON_HOUSEHOLD])
  expect(phone?.spec.group).toBe('home')

  // Any other loss of the router shows the banner as before.
  testbed.freezeCore()
  await expect(back.getByText("Can't reach the router")).toBeVisible({ timeout: 15_000 })
  await expect(back.getByText(/Join the Wi-Fi/)).toHaveCount(0)
  testbed.thawCore()
})

test('a restore at first boot on the phone on the setup Wi-Fi names no cable while it waits for the router', async ({ testbed }) => {
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await expect.poll(() => onTheRadio(testbed), 'the setup Wi-Fi').toBeNull()
  await testbed.sim('join', PHONE)
  await testbed.device(PHONE, 'phone')
  const page = await testbed.phone({ device: PHONE })
  // The router accepts the file and starts again on it, and this page doesn't reach it any more.
  let tried = 0
  await page.route('**/api/v1/system/restore', (route) => route.fulfill({ status: 202 }))
  await page.route('**/api/v1/accounts/root/sessions', (route) => {
    tried += 1
    return route.abort()
  })
  await page.clock.install()
  await page.goto('/')
  await button(page, 'Restore a saved configuration').click()
  await page.getByLabel('Configuration file').setInputFiles({ name: 'configuration.age', mimeType: 'application/octet-stream', buffer: Buffer.from('a file') })
  await page.getByLabel("The file's password").fill(PASSWORD)
  await button(page, 'Restore').click()

  await expect.poll(() => tried).toBeGreaterThan(0)
  const rejoin = page.getByText("If this page doesn't continue, turn this device's Wi-Fi off and on.")
  await expect(rejoin, 'not yet').toHaveCount(0)
  await page.clock.fastForward(15_000)
  await expect(rejoin, "once the router hasn't answered for 15 seconds").toBeVisible()
  await expect(page.getByText(/network cable/)).toHaveCount(0)
})
