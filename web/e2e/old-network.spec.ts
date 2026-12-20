// The old network (#320, #321, part of #316): once another DHCP server on the LAN is silenced, the
// router serves its own range again but keeps its address in that server's range until its lease
// there runs out. A browser that came to the router at that address, and only such a browser, shows a
// banner at the top of every page counting down to then. A device still at an address in that range
// is tagged wherever it is shown, until it asks the router for an address and gets one of its own.
//
// The test's browser maps every name and address to this computer (testbed.ts, `browserArgs`), so a
// page opened at the address the simulated box holds reaches the core on the loopback, asking for
// that address.
import type { Locator, Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

/** The address the simulated box holds in the access point's range on port 3. */
const OLD = '192.168.1.100'

/** The banner, as a page at the old address shows it. */
const banner = (page: Page) => page.getByRole('alert').filter({ hasText: "You're on the old network." })

/** The addresses the router holds in another DHCP server's range, with when each ends. */
async function held(testbed: Testbed) {
  const wan = (await testbed.get('/api/v1/wans/1')).body as { status: { held_addresses: { address: string; until: string }[] } }
  return wan.status.held_addresses
}

/** Opens `url` on `page`, and resolves once the page has asked the router whether it came by the old network. */
async function open(page: Page, url: string) {
  const asked = page.waitForResponse((r) => r.url().endsWith('/api/v1/system/old-address'))
  await page.goto(url)
  expect((await asked).status()).toBe(200)
}

test('a browser at the router\'s old address counts down to when it stops working, once that network\'s DHCP server is silenced, and no other browser does (#320)', async ({ testbed }) => {
  test.setTimeout(60_000)
  await testbed.start()
  await testbed.sim('upstream', '1')
  // An access point at its factory settings hands out 192.168.1.0/24 behind port 3: the router holds an address there.
  await testbed.sim('upstream', '3', '--address', OLD, '--server', '02:00:00:00:01:01')
  await expect.poll(async () => (await held(testbed)).map((h) => h.address)).toEqual([OLD])
  const old = await testbed.phone()

  // While that server still hands out addresses, reconnecting would only get one of its own again.
  await open(old, `https://${OLD}:${testbed.httpsPort}/`)
  await expect(old.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
  await expect(banner(old)).toHaveCount(0)

  // Its DHCP is turned off: the router serves its own range again, and keeps the old address until its lease ends, an hour on.
  await testbed.sim('unplug', '3')
  await expect(banner(old)).toHaveText(/^You're on the old network\. Reconnect to get a new address\. This one stops working in 59:\d\d\.$/, { timeout: 10_000 })
  await expect(old.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
  // It counts down, second by second.
  const first = await banner(old).textContent()
  await expect(banner(old)).not.toHaveText(first!)

  // The router's clock reaches 5 minutes 42 seconds before the lease ends.
  const until = Date.parse((await held(testbed))[0].until)
  await testbed.sim('clock', new Date(until - 342_000).toISOString())
  await expect(banner(old)).toHaveText(/This one stops working in 5:[0-4]\d\.$/, { timeout: 10_000 })

  // A browser at the router's own name, or its own address, never shows it.
  const lan = (JSON.parse(await testbed.sim('show')) as { networks: { lan_address: string } }).networks.lan_address
  for (const url of ['/', `https://${lan}:${testbed.httpsPort}/`]) {
    const page = await testbed.phone()
    await open(page, url)
    await expect(page.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
    await expect(banner(page)).toHaveCount(0)
  }

  // Every page shows it at the old address: the sign-in page too, once the admin password exists.
  await testbed.savePassword()
  await open(old, `https://${OLD}:${testbed.httpsPort}/`)
  await expect(old.getByRole('heading', { name: 'Sign in' })).toBeVisible()
  await expect(banner(old)).toHaveText(/This one stops working in 5:\d\d\.$/)
})

/** A laptop behind port 3, at an address the access point there handed out (#321). */
const LAPTOP = '02:00:00:00:00:51'
/** What a device on the old network says, in its row and on its sheet. */
const TAG = 'On the old network: unplug it and plug it in again.'

/** The laptop on the network map, as it is named there. */
const onMap = (page: Page): Locator => page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /^Device 00:51 / })

/** An access point at its factory settings hands out 192.168.1.0/24 behind port 3, where the laptop took an address. */
async function laptopOnTheOldNetwork(testbed: Testbed) {
  await testbed.start()
  await testbed.sim('upstream', '1')
  await testbed.sim('upstream', '3', '--address', OLD, '--server', '02:00:00:00:01:01')
  await expect.poll(async () => (await held(testbed)).map((h) => h.address)).toEqual([OLD])
  await testbed.sim('online', LAPTOP, '192.168.1.50', '--port', '3')
}

test('a device still on the old network is tagged on setup\'s map, on its sheet and in the Devices step, until it gets an address in the router\'s range (#321)', async ({ testbed }) => {
  test.setTimeout(60_000)
  await laptopOnTheOldNetwork(testbed)
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()

  // While the access point still hands out addresses, the router serves nobody there: nothing to tag.
  await expect(onMap(page)).toHaveAccessibleName('Device 00:51 Home')

  // Its DHCP is turned off: the router serves its own range again, and the laptop is still on the old one.
  await testbed.sim('unplug', '3')
  await expect(onMap(page)).toHaveAccessibleName('Device 00:51 Home · on the old network', { timeout: 10_000 })
  await onMap(page).click()
  const sheet = page.getByRole('dialog')
  await expect(sheet.getByText(TAG, { exact: true })).toBeVisible()
  await sheet.getByRole('button', { name: 'Done' }).click()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  const row = page.getByRole('button', { name: /^Device 00:51/ })
  await expect(row).toContainText(TAG)

  // Plugged in again, it asks the router, and gets an address in the router's own range.
  await testbed.sim('lease', LAPTOP, '--port', '3', '--in-subnet')
  await expect(row).not.toContainText(TAG)
  await row.click()
  await expect(sheet.getByRole('textbox', { name: 'Name' })).toBeVisible()
  await expect(sheet.getByText(TAG)).toHaveCount(0)
  await sheet.getByRole('button', { name: 'Done' }).click()
  await page.getByRole('button', { name: 'Back' }).click()
  await expect(onMap(page)).toHaveAccessibleName('Device 00:51 Home')
})

test('after Activate a device still on the old network is tagged in the Devices tab, on its sheet and on the map, until it gets an address in its group\'s range (#321)', async ({ testbed }) => {
  test.setTimeout(60_000)
  await laptopOnTheOldNetwork(testbed)
  await testbed.sim('unplug', '3')
  await expect.poll(async () => ((await testbed.get('/api/v1/wans/1')).body as { status: { other_routers: number[] } }).status.other_routers).toEqual([])
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const tabs = page.getByRole('navigation', { name: 'Tabs' })

  await tabs.getByRole('button', { name: 'Devices' }).click()
  const row = page.getByRole('button', { name: /^Device 00:51/ })
  await expect(row).toContainText(TAG)
  await row.click()
  const sheet = page.getByRole('dialog')
  await expect(sheet.getByText(TAG, { exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()
  await tabs.getByRole('button', { name: 'Network' }).click()
  await expect(onMap(page)).toHaveAccessibleName('Device 00:51 Home · on the old network')

  // Plugged in again, it gets an address in Home's subnet.
  await testbed.sim('lease', LAPTOP, '--port', '3', '--in-subnet')
  await expect(onMap(page)).toHaveAccessibleName('Device 00:51 Home')
  await tabs.getByRole('button', { name: 'Devices' }).click()
  await expect(row).toContainText('Online')
  await expect(row).not.toContainText(TAG)
})
