// The router's own Wi-Fi (#504) at phone width: Settings turns it off and on, and off reverts unless a
// device still reaches the router without it, since a router with nothing but the internet's cable and
// no Wi-Fi is one nobody reaches. A Wi-Fi card that can't serve a Wi-Fi is said on the router's page
// and the Wi-Fi's.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const row = (page: Page) => page.getByRole('switch', { name: "Router's Wi-Fi" })
const handed = async (testbed: Testbed) => JSON.parse(await testbed.sim('show')).wifi
const pending = async (testbed: Testbed) => (await testbed.get('/api/v1/changesets/pending')).status

/** A router with one port, the internet's, and a radio of its own, activated; and its Settings tab. */
async function settings(testbed: Testbed, link = { through: true }) {
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await testbed.sim('clock', '2030-01-07T12:00:00Z')
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.routeWebSocket(/\/api\/v1\/events$/, (socket) => (link.through ? void socket.connectToServer() : void socket.close()))
  await page.goto('/#settings')
  await expect(row(page)).toBeChecked()
  return page
}

async function turnOff(page: Page) {
  await row(page).click()
  const sheet = page.getByRole('dialog', { name: "Turn off the router's Wi-Fi" })
  await expect(sheet.getByText('Unless a signed-in device reaches Wrenway within 90 seconds, the Wi-Fi turns on again.')).toBeVisible()
  await sheet.getByRole('button', { name: 'Turn off' }).click()
  await expect(sheet).toHaveCount(0)
}

test('Settings turns the router’s own Wi-Fi off, which stays off once a page still reaches the router, and on again at once', async ({ testbed }) => {
  const page = await settings(testbed)

  await row(page).click()
  await page.getByRole('button', { name: 'Cancel' }).click()
  await expect(row(page), 'nothing changed').toBeChecked()
  await turnOff(page)

  await expect(row(page)).not.toBeChecked()
  await expect.poll(() => handed(testbed)).toMatchObject({ on_router: false, on_screen: false })
  await expect.poll(() => pending(testbed), 'the page confirms it').toBe(404)
  await expect(page.getByRole('button', { name: 'Wi-Fi country' })).toHaveCount(0)

  await row(page).click()

  await expect(row(page)).toBeChecked()
  await expect.poll(() => handed(testbed)).toMatchObject({ on_router: true, on_screen: true })
  expect(await pending(testbed), 'nobody is cut off, so nothing to confirm').toBe(404)
  await expect(page.getByRole('button', { name: 'Wi-Fi country' })).toBeVisible()
})

test('with nothing but the internet’s cable in the router, its Wi-Fi turned off comes back by itself', async ({ testbed }) => {
  const link = { through: true }
  const page = await settings(testbed, link)
  // The phone was on that Wi-Fi: once it is off, no new connection of its gets through.
  link.through = false

  await turnOff(page)
  await expect.poll(() => handed(testbed)).toMatchObject({ on_router: false })
  await expect(page.getByRole('alert')).toContainText("Turned off the router's own Wi-Fi")
  await testbed.sim('clock', '2030-01-07T12:02:00Z')

  await expect.poll(() => handed(testbed), 'serving again').toMatchObject({ on_router: true })
  await expect(page.getByRole('alert')).toContainText('Reverted:')
  await expect(row(page)).toBeChecked()
})

test('a Wi-Fi card that can’t serve a Wi-Fi is said in setup, on the router’s page and the Wi-Fi’s, with no alarm', async ({ testbed }) => {
  const line = "This router's Wi-Fi card can't serve a Wi-Fi. Use an access point."
  await testbed.startSimulator(['--radio', 'unusable'])
  await testbed.startCore()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await expect.poll(async () => (await testbed.get('/api/v1/wifi')).status, 'the access point brings the Wi-Fi in').toBe(200)
  await testbed.savePassword()
  await expect.poll(async () => (await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'wifi' } })).status).toBe(200)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByText(line), 'the Wi-Fi step of setup').toBeVisible()
  await testbed.activate()
  await page.goto('/#settings')
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  await expect(row(page), 'nothing to turn off').toHaveCount(0)

  const tab = (name: string) => page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name }).click()
  await tab('Home')
  await page.getByRole('main').getByRole('button', { name: 'Wi-Fi', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'Wi-Fi' }).getByText(line)).toBeVisible()
  await page.keyboard.press('Escape')

  await tab('Network')
  await page.getByRole('button', { name: 'Router', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'Router' }).getByText(line)).toBeVisible()
  const anomalies = (await testbed.get('/api/v1/anomalies')).body as { items: { status: { kind: string } }[] }
  expect(anomalies.items.map((a) => a.status.kind)).not.toContain('wifi_refused')
})
