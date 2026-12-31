// The check page, first boot's first step past the welcome, at phone width: the WAN picks itself from what the
// hardware simulator reports on each port, and the page follows it live. The owner can set the WAN
// by hand. Another router handing out addresses on a LAN port is not named here: the appliance
// stays quiet on the LAN untagged instead, and Ready names it (activate.spec.ts).
import type { Locator, Page } from '@playwright/test'
import { dhcpArea, expect, networksArea, test } from './testbed'

test('with no lease the check asks for the internet cable; a lease, then the internet, turn it green without a refresh', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await expect(page.getByText('No internet cable')).toBeVisible()
  await expect(page.getByText('Plug the internet cable into a free port')).toBeVisible()

  // A cable to the modem: the modem hands out an address, but its line isn't up yet.
  await testbed.sim('upstream', '2')
  await expect(page.getByText('Port 2 · No internet')).toBeVisible()
  await expect(page.getByText('The internet cable is in, but no internet comes through')).toBeVisible()

  // The modem's line comes up later; the page has nothing to wait for and turns green by itself.
  await testbed.sim('internet', '2', 'up')
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
  await expect(page.getByText(/no internet comes through/)).toBeHidden()
})

test('with leases on several ports, the first to reach the internet is the WAN without waiting for the others', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await testbed.sim('upstream', '1')
  await testbed.sim('upstream', '3')
  await expect(page.getByText('Port 1 · No internet')).toBeVisible()

  await testbed.sim('upstream', '2', '--internet')

  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
})

test('moving the cable moves the WAN, and after a restart of the core the check runs again', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await testbed.sim('upstream', '1', '--internet')
  await expect(page.getByText('Port 1 · Connected')).toBeVisible()

  await testbed.sim('unplug', '1')
  await expect(page.getByText('No internet cable')).toBeVisible()
  await testbed.sim('upstream', '2', '--internet')
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()

  // While the core is stopped, the cable goes back to port 1. The page stays open and reconnects.
  await testbed.stopCore()
  await testbed.sim('unplug', '2')
  await testbed.sim('upstream', '1', '--internet')
  await testbed.startCore()

  await expect(page.getByText('Port 1 · Connected')).toBeVisible()
})

test('the WAN row names its port, and shows its address and upstream gateway only when asked', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await expect(page.getByText('No internet cable')).toBeVisible()
  const wan = page.getByRole('button', { name: /Internet/ })
  const sheet = page.getByRole('dialog', { name: 'Internet' })

  // Without a lease the details are empty, and the box's ports are there to choose the WAN from.
  await wan.click()
  await expect(sheet.getByRole('checkbox')).toHaveText(['1', '2', '3', '4', 'Mobile'])
  await expect(sheet.getByRole('checkbox', { checked: true })).toHaveCount(0)
  await expect(sheet.getByText('—')).toHaveCount(2)
  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()

  await testbed.sim('upstream', '2', '--internet')
  await expect(wan).toContainText('Port 2 · Connected')
  await expect(page.getByText('198.51.100.102')).toHaveCount(0)

  await wan.click()
  await expect(sheet.getByText('198.51.100.102', { exact: true })).toBeVisible()
  await expect(sheet.getByText('198.51.100.1', { exact: true })).toBeVisible()
  await expect(sheet.getByRole('checkbox', { name: 'Port 2' })).toBeChecked()
  // Each with the copy icon after it, which copies the bare address.
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: testbed.url })
  await sheet.getByRole('button', { name: 'Copy address' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('198.51.100.102')
  await sheet.getByRole('button', { name: 'Copy gateway' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe('198.51.100.1')
})

test('until the core reaches the HAL, the check says it is checking, never that there is no cable', async ({ testbed }) => {
  await testbed.startCore()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await expect(page.getByText('Checking…')).toBeVisible()
  await expect(page.getByText('No internet cable')).toHaveCount(0)
  await expect(page.getByText('Plug the internet cable into a free port')).toHaveCount(0)
  await expect(page.getByRole('button', { name: /Internet/ }), 'no ports to choose from yet').toHaveCount(0)

  await testbed.startSimulator()

  await expect(page.getByText('No internet cable')).toBeVisible()
  await expect(page.getByText('Checking…')).toHaveCount(0)
})

test('a restart of the core keeps the WAN when no cable moved', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  // An old router on port 1 got its lease first; the modem on port 2 reached the internet first.
  await testbed.sim('upstream', '1')
  await testbed.sim('upstream', '2', '--internet')
  await testbed.sim('internet', '1', 'up')
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()

  await testbed.restartCore()

  // The new core picks the same port again from what the simulator reports, times included.
  const wanPort = async () => ((await testbed.get('/api/v1/wans')).body as { items: { spec: { port: number } }[] }).items[0].spec.port
  await expect.poll(wanPort).toBe(2)
  await page.reload()
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
})

test('the owner makes a port with no lease the WAN; a later lease elsewhere does not move it, nor does a restart of the core', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await testbed.sim('upstream', '2', '--internet')
  const wan = page.getByRole('button', { name: /Internet/ })
  await expect(wan).toContainText('Port 2 · Connected')

  // The owner corrects the pick: the internet is to come in on port 4, where there is no cable yet.
  await wan.click()
  const sheet = page.getByRole('dialog', { name: 'Internet' })
  await sheet.getByRole('checkbox', { name: 'Port 4' }).click()
  await expect(sheet.getByRole('checkbox', { name: 'Port 4' })).toBeChecked()
  await expect(sheet.getByRole('checkbox', { name: 'Port 2' })).not.toBeChecked()
  await expect(sheet.getByText('Port 4 · No internet cable')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(wan).toContainText('Port 4 · No internet cable')
  await expect(page.getByText('Plug the internet cable into port 4')).toBeVisible()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).networks).toEqual(networksArea(4))

  // A lease that reaches the internet on another port doesn't take the WAN back.
  await testbed.sim('upstream', '3', '--internet')
  const otherRouters = async () => ((await testbed.get('/api/v1/wans/1')).body as { status: { other_routers: number[] } }).status.other_routers
  await expect.poll(otherRouters).toContain(3)
  await expect(wan).toContainText('Port 4 · No internet cable')
  expect(JSON.parse(await testbed.sim('show')).networks).toEqual(networksArea(4))

  // Nor does a restart of the core, which would pick port 2 by itself.
  await testbed.restartCore()
  await page.reload()
  await expect(wan).toContainText('Port 4 · No internet cable')

  // The cable goes into port 4, and the check turns green by itself.
  await testbed.sim('upstream', '4', '--internet')
  await expect(wan).toContainText('Port 4 · Connected')
})

test('an old router left on a LAN port is not named on the check page; its port stays in the LAN, where the appliance serves nobody untagged and holds an address in its range', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await testbed.sim('upstream', '2', '--internet')
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
  const dhcp = async () => JSON.parse(await testbed.sim('show')).dhcp
  await expect.poll(dhcp).toEqual(dhcpArea([1, 3, 4]))

  // An old router left on the LAN side hands out addresses from its factory range on port 3; it has
  // no internet of its own.
  await testbed.sim('upstream', '3', '--address', '192.168.1.100', '--server', '02:00:00:00:01:01')

  await expect.poll(dhcp).toEqual(dhcpArea([1, 3, 4], undefined, [], { hold: [3] }))
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
  await expect(page.getByText('Another router is handing out addresses on this port')).toHaveCount(0)

  // Unplugged, the appliance serves the LAN untagged again.
  await testbed.sim('unplug', '3')
  await expect.poll(dhcp).toEqual(dhcpArea([1, 3, 4]))
})

test('the firmware row, under the internet check, shows the installed version alone, the same with internet and without', async ({ testbed }) => {
  await testbed.start()
  const version = ((await testbed.get('/api/v1/system')).body as { status: { version: string } }).status.version
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  const noCable = page.getByText('No internet cable')
  await expect(noCable).toBeVisible()
  const row = firmwareRow(page)
  const installed = row.getByText(version, { exact: true })
  await expect(installed).toBeVisible()

  // Nothing about firmware is checked yet, so the row offers nothing and claims nothing.
  await expect(row).not.toContainText(/update|current|checking|release notes/i)
  await expect(page.getByRole('button', { name: /firmware|update/i })).toHaveCount(0)
  const internet = await page.getByRole('button', { name: /Internet/ }).boundingBox()
  expect((await row.boundingBox())!.y).toBeGreaterThan(internet!.y)

  // In a neutral colour: neither the amber of a check that needs attention nor the green of one
  // that passed, and the same once the internet comes through.
  const looks = async () => ({ text: await row.innerText(), color: await colour(installed) })
  const offline = await looks()
  expect(offline.color).not.toBe(await colour(noCable))
  await testbed.sim('upstream', '2', '--internet')
  const connected = page.getByText('Port 2 · Connected')
  await expect(connected).toBeVisible()
  expect(offline.color).not.toBe(await colour(connected))
  expect(await looks()).toEqual(offline)
})

/** The firmware row of the check page. */
function firmwareRow(page: Page) {
  return page.locator('div').filter({ has: page.getByText('Firmware', { exact: true }) }).last()
}

/** The colour an element's text is drawn in. */
function colour(element: Locator) {
  return element.evaluate((e) => getComputedStyle(e).color)
}

test('the WAN sheet refuses the port the phone driving setup is on, with one line why, and takes another', async ({ testbed }) => {
  // The phone is behind an access point on port 2: as the WAN, port 2 would serve it nothing (#355).
  const PHONE = '02:00:00:00:00:01'
  await testbed.start()
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--port', '2')
  const page = await testbed.phone({ device: PHONE })
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await page.getByRole('button', { name: /Internet/ }).click()
  const sheet = page.getByRole('dialog', { name: 'Internet' })
  const why = sheet.getByRole('alert')

  await sheet.getByRole('checkbox', { name: 'Port 2' }).click()
  await expect(why).toHaveText('You are connected through port 2. Pick another port.')
  await expect(sheet.getByRole('checkbox', { name: 'Port 2' })).not.toBeChecked()

  await sheet.getByRole('checkbox', { name: 'Port 3' }).click()
  await expect(sheet.getByRole('checkbox', { name: 'Port 3' })).toBeChecked()
  await expect(why).toBeHidden()
})
