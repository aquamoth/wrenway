// Ready and Activate, the end of first boot, at phone width: Activate needs only the admin
// password, leaves the wizard for good, and from then on the core hands the simulator the
// reachability the access groups say, with the WAN fixed where it was.
import type { Page } from '@playwright/test'
import { PASSWORD, dhcpArea, expect, networksArea, radiusArea, test, type Testbed } from './testbed'

/** Walks a fresh appliance's wizard to the Ready page with no internet, saving the suggested password or
 *  `password`, and leaving every device in Untrusted. */
async function toReady(page: Page, password?: string) {
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  if (password) await page.getByLabel('Admin password').fill(password)
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Ready' })).toBeVisible()
}

/** Chooses port `port` as the internet port on the Ready page, which asks for one while the router has found none (#488). */
async function choosePort(page: Page, port: number) {
  const ports = page.getByRole('group', { name: 'Choose the port for the internet cable.' })
  await ports.getByRole('checkbox', { name: `Port ${port}` }).click()
  await expect(ports.getByRole('checkbox', { name: `Port ${port}` })).toBeChecked()
}

/** The warning card at the top of Ready that says what to do before Activate (#318, #319). */
const heldBack = (page: Page) => page.getByRole('alert').filter({ hasText: 'DHCP' }).getByRole('paragraph')
/** The daily view, which the web UI opens on once the appliance is activated: its four tabs. */
const daily = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })

/** What the simulator says the core last handed each area (without what answers SNMP, how many times the box restarted, the ports it bounced, the RADIUS Disconnects it sent, the devices it took off its own Wi-Fi, and the install stick and disks, which `show` lists too). */
async function areas(testbed: Testbed) {
  const shown = JSON.parse(await testbed.sim('show'))
  for (const key of ['snmp', 'reboots', 'bounced', 'disconnected', 'dropped_from_wifi', 'live', 'disks', 'installed_on', 'plugin_states']) delete shown[key]
  return shown
}

/** The built-in groups that route, as the simulator is handed them, with these devices in each. Home reaches them all and, as it has
 *  management access, reaches the Infrastructure network too. */
function routed({ home = [], visitors = [], untrusted = [] }: { home?: string[]; visitors?: string[]; untrusted?: string[] }) {
  return [
    { id: 'home', devices: home, reaches: ['home', 'untrusted', 'visitors', 'infrastructure'], internet: true, management: true, captive: false, sites: false },
    { id: 'visitors', devices: visitors, reaches: [], internet: true, management: false, captive: false, sites: false },
    { id: 'untrusted', devices: untrusted, reaches: [], internet: true, management: false, captive: false, sites: false },
  ]
}

/** The Infrastructure network, as the simulator is handed it: nobody trusted a switch or an access point here, and
 *  it has the internet from the start, so its switches can install their packages (#214). */
const infrastructure = () => ({ id: 'infrastructure', devices: [], reaches: [], internet: true, management: false, captive: false, sites: false })

/** The reachability area before Activate, with nobody driving setup: every device in the setup group, which is
 *  captive, reaches the management and nothing else, and is the default group. Nobody is black-holed. */
function inSetup(devices: string[]) {
  const setup = { id: 'setup', devices, reaches: [], internet: false, management: true, captive: true, sites: false }
  return { groups: [...routed({}), infrastructure(), setup], default_group: 'setup', black_hole: [], black_hole_ports: [], paused: [] }
}

/** The reachability area from Activate on: no setup group, and Untrusted the default group. */
function afterActivate(groups: ReturnType<typeof routed>, black_hole: string[] = []) {
  return { groups: [...groups, infrastructure()], default_group: 'untrusted', black_hole, black_hole_ports: [], paused: [] }
}

/** The rate limits as the simulator is handed them: Untrusted's throttle, with these devices in it. */
function throttled(untrusted: string[]) {
  return { groups: [{ id: 'untrusted', devices: untrusted, download_kbps: 1000, upload_kbps: 1000 }] }
}

test('Activate on the Ready page needs no internet, leaves the wizard for the daily view, and the wizard is gone for good', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await toReady(page)
  await expect(page.getByText('No internet yet')).toBeVisible()
  await expect(page.getByText('Admin password')).toBeVisible()
  // On unless the owner turns it off (#399).
  const automatic = page.getByRole('switch', { name: 'Automatic updates' })
  await expect(automatic).toBeChecked()
  await page.screenshot({ path: test.info().outputPath('ready.png') })
  await automatic.click()
  await expect.poll(() => page.evaluate(async () => (await (await fetch('/api/v1/system/firmware')).json()).spec.automatic)).toBe(false)

  await choosePort(page, 1)
  await page.getByRole('button', { name: 'Activate', exact: true }).click()

  await expect(daily(page)).toBeVisible()
  await expect(page.getByRole('button', { name: 'Back' })).toHaveCount(0)
  await page.reload()
  await expect(daily(page)).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Ready' })).toHaveCount(0)

  // It ran once: the appliance refuses it again, and refuses to move the wizard.
  const again = await page.evaluate(async () => (await fetch('/api/v1/setup/activate', { method: 'POST', headers: { 'Wrenway-Anti-Forgery': '1' } })).status)
  expect(again).toBe(409)
  const moved = await page.evaluate(async () => (await fetch('/api/v1/setup', { method: 'PATCH', headers: { 'Wrenway-Anti-Forgery': '1', 'Content-Type': 'application/json' }, body: JSON.stringify({ spec: { step: 'check' } }) })).status)
  expect(moved).toBe(422)
})

test('while another router hands out addresses on the LAN, Activate is disabled and names it, until that router is silenced', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1')
  await expect.poll(async () => (await areas(testbed)).networks).toEqual(networksArea(1))
  // An old router left on the LAN side hands out addresses from its factory range on port 3.
  await testbed.sim('upstream', '3', '--address', '192.168.1.100', '--server', '02:00:00:00:01:01')
  await expect.poll(async () => (await areas(testbed)).dhcp).toEqual(dhcpArea([2, 3, 4], undefined, [], { hold: [3] }))
  const page = await testbed.phone()
  await toReady(page)

  const activate = page.getByRole('button', { name: 'Activate', exact: true })
  await expect(activate).toBeDisabled()
  await expect(heldBack(page)).toHaveText('Turn off DHCP on the router on port 3, or adopt it.')
  // It heads the page, above what was set.
  const [card, line] = await Promise.all([heldBack(page).boundingBox(), page.getByText('Admin password', { exact: true }).boundingBox()])
  expect(card!.y).toBeLessThan(line!.y)

  // Its DHCP is turned off: once it is silent the appliance serves the LAN untagged again, and Activate is offered.
  await testbed.sim('unplug', '3')
  await expect(activate).toBeEnabled()
  await expect(heldBack(page)).toHaveCount(0)
  expect((await areas(testbed)).dhcp).toEqual(dhcpArea([2, 3, 4]))
  await activate.click()
  await expect(daily(page)).toBeVisible()
})

test('while a DHCP server answers on one of the router\'s VLANs, it serves nobody and Activate is disabled, until that server is gone', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1')
  await expect.poll(async () => (await areas(testbed)).networks).toEqual(networksArea(1))
  // Port 3 leads into someone else's network, whose DHCP server answers on VLAN 20.
  await testbed.sim('upstream', '3', '--vlan', '20')
  await expect.poll(async () => (await areas(testbed)).dhcp).toEqual(dhcpArea([2, 3, 4], undefined, [], undefined, true))
  const page = await testbed.phone()
  await toReady(page)

  const activate = page.getByRole('button', { name: 'Activate', exact: true })
  await expect(activate).toBeDisabled()
  await expect(heldBack(page)).toHaveText('Unplug port 3, or turn off DHCP on VLAN 20 behind it.')

  await testbed.sim('unplug', '3')
  await expect(activate).toBeEnabled()
  await expect(heldBack(page)).toHaveCount(0)
  expect((await areas(testbed)).dhcp).toEqual(dhcpArea([2, 3, 4]))
})

test('a browser still on the wizard when another activates leaves it at its next move', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  // The page would hear the activation live and leave by itself; this test is about the page that
  // missed it, so its live socket drops what it is told of setup once the other activates.
  const link = { deaf: false }
  await page.routeWebSocket(/\/api\/v1\/events$/, (socket) => {
    socket.connectToServer().onMessage((message) => {
      if (!(link.deaf && typeof message === 'string' && message.startsWith('{"topic":"setup"'))) socket.send(message)
    })
  })
  await toReady(page, PASSWORD)

  link.deaf = true
  await testbed.signIn()
  await testbed.activate()
  await page.getByRole('button', { name: 'Back' }).click()

  await expect(daily(page)).toBeVisible()
})

test('before Activate every device is in the setup group; after it one found during setup is routed in Home, new ones in Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.savePassword()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await expect.poll(async () => (await areas(testbed)).reachability).toEqual(inSetup(['02:00:00:00:00:01']))

  await testbed.activate()

  await expect.poll(async () => (await areas(testbed)).reachability).toEqual(afterActivate(routed({ home: ['02:00:00:00:00:01'] })))
  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'laptop')
  await expect.poll(async () => (await areas(testbed)).reachability).toEqual(afterActivate(routed({ home: ['02:00:00:00:00:01'], untrusted: ['02:00:00:00:00:02'] })))
})

test('devices placed on the Devices step are routed by their groups once Activate is pressed, and the Black hole stays black-holed', async ({ testbed }) => {
  await testbed.start()
  const devices = [['02:00:00:00:00:01', 'tablet'], ['02:00:00:00:00:02', 'tv'], ['02:00:00:00:00:03', 'stranger'], ['02:00:00:00:00:04', 'laptop'], ['02:00:00:00:00:05', 'phone']]
  for (const [mac, name] of devices) {
    await testbed.sim('lease', mac, '--hostname', name)
  }
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Set up' }).click()
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()

  // One goes to each group, the phone into Untrusted by way of Visitors, and the laptop stays where it
  // was found, in Home (#203).
  const moves: [string, string[]][] = [['tablet', ['Home']], ['tv', ['Visitors']], ['stranger', ['Black hole']], ['phone', ['Visitors', 'Untrusted']]]
  for (const [name, groups] of moves) {
    await page.getByRole('button', { name: new RegExp(name) }).click()
    const sheet = page.getByRole('dialog')
    for (const group of groups) {
      await sheet.getByRole('radio', { name: group }).click()
      await expect(sheet.getByRole('radio', { name: group })).toBeChecked()
    }
    await sheet.getByRole('button', { name: 'Done' }).click()
    await expect(sheet).toBeHidden()
    await expect(page.getByRole('button', { name: new RegExp(name) })).toContainText(groups[groups.length - 1])
  }
  const every = devices.map(([mac]) => mac)
  expect((await areas(testbed)).reachability).toEqual(inSetup(every))
  await page.getByRole('button', { name: 'Next', exact: true }).click()

  await choosePort(page, 1)
  await page.getByRole('button', { name: 'Activate', exact: true }).click()

  await expect(daily(page)).toBeVisible()
  await expect.poll(async () => (await areas(testbed)).reachability).toEqual(
    afterActivate(routed({ home: ['02:00:00:00:00:01', '02:00:00:00:00:04'], visitors: ['02:00:00:00:00:02'], untrusted: ['02:00:00:00:00:05'] }), ['02:00:00:00:00:03']),
  )
})

test('after Activate a lease on another port does not move the WAN, and that port is still served, the other router blocked', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1')
  await expect.poll(async () => (await areas(testbed)).networks).toEqual(networksArea(1))

  await testbed.activate()
  await testbed.sim('upstream', '2', '--internet')

  // Port 2 is another router now, which the core names (#312).
  const otherRouters = async () => ((await testbed.get('/api/v1/wans/1')).body as { status: { other_routers: number[] } }).status.other_routers
  await expect.poll(otherRouters).toEqual([2])
  expect((await areas(testbed)).dhcp).toEqual(dhcpArea([2, 3, 4], {}))
  expect((await areas(testbed)).networks).toEqual(networksArea(1, true))
})

test('after a restart of the core the appliance is still activated, and the simulator is handed the same state', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  const activated = {
    networks: networksArea(1, true),
    reachability: afterActivate(routed({ untrusted: ['02:00:00:00:00:01'] })),
    rate_limits: throttled(['02:00:00:00:00:01']),
    dhcp: dhcpArea([2, 3, 4], { untrusted: ['02:00:00:00:00:01'] }),
    internet_off: { groups: [] },
    name_filters: { filters: [] },
    radius: radiusArea({ untrusted: ['02:00:00:00:00:01'] }),
    wifi: null,
    alarm: { wake_at: null },
    // Handed once there is a plugin to run or erase (e2e/plugins.spec.ts).
    plugins: null,
  }
  await expect.poll(() => areas(testbed)).toEqual(activated)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(daily(page)).toBeVisible()

  // While the core is stopped, the modem's cable is pulled and a new device asks for an address.
  // The simulator keeps what the old core handed it, so only the new core can make it what follows.
  await testbed.stopCore()
  await testbed.sim('unplug', '1')
  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'laptop')
  await testbed.startCore()

  await page.reload()
  await expect(daily(page)).toBeVisible()
  // Still activated: the new device is routed in Untrusted, and the WAN stays on port 1 with no
  // lease there (a core that wasn't activated would have no WAN, and serve DHCP on port 1).
  await expect.poll(() => areas(testbed)).toEqual({
    networks: networksArea(1, true),
    reachability: afterActivate(routed({ untrusted: ['02:00:00:00:00:01', '02:00:00:00:00:02'] })),
    rate_limits: throttled(['02:00:00:00:00:01', '02:00:00:00:00:02']),
    dhcp: dhcpArea([2, 3, 4], { untrusted: ['02:00:00:00:00:01', '02:00:00:00:00:02'] }),
    internet_off: { groups: [] },
    name_filters: { filters: [] },
    radius: radiusArea({ untrusted: ['02:00:00:00:00:01', '02:00:00:00:00:02'] }),
    wifi: null,
    alarm: { wake_at: null },
    plugins: null,
  })
})
