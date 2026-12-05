// The Network tab of the daily view at phone width: the wiring scheme of the box's ports, live. The
// router drawn large with the Internet on its WAN port and what is plugged into its LAN ports under
// it (a device alone, a reported switch, an inferred switch); a tap on a neighbour moves the scheme
// to it, and the path on top back; a neighbour's own neighbours unfold in place; filters pick which
// devices it draws. The Internet, the router and each switch and access point keep the dot that says
// whether they are reachable. The owner walks the network along the links the router worked out,
// which nobody confirms or changes (#160). A Wi-Fi device's wire, solid blue, carries its signal, as
// its access point tells (#155, #166). A switch in the Black hole stays on the scheme, with its pill,
// and its sheet takes it out again; a device in Untrusted, or a switch nobody trusted, is hidden while
// it is offline (#166). The household's Wi-Fi is on the Home tab (home-wifi.spec.ts). That
// no two cables cross, and each runs from its port to its neighbour's uplink, is the layout's unit
// tests' (src/pages/network/layout.test.ts).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const DESKTOP = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const A_VIRTUAL_MACHINE = '02:00:00:00:00:03'
const PRINTER = '02:00:00:00:00:04'
const HALL_SWITCH = '02:00:00:00:00:21'
/** Blue, as the Wi-Fi's wires are drawn (`BLUE` in src/pages/network/shapes.ts). */
const BLUE = '#3b82f6'

const scheme = (page: Page) => page.getByRole('list', { name: 'Network' })
/** The item of the scheme named `name`: a switch, an access point or the router by its name, a device by its name and its group's. */
const item = (page: Page, name: string | RegExp) => scheme(page).getByRole('listitem').filter({ has: page.getByRole('button', { name, exact: true }) })
const internet = (page: Page) => scheme(page).getByRole('listitem').filter({ hasText: 'Internet' })
const reachable = (place: ReturnType<typeof item>) => place.getByRole('img', { name: 'Reachable' })
const unreachable = (place: ReturnType<typeof item>) => place.getByRole('img', { name: 'Not reachable' })
const device = (page: Page, name: string) => scheme(page).getByRole('button', { name: new RegExp(`^${name} `) })
const path = (page: Page) => page.getByRole('navigation', { name: 'Path' })

type Item = { id: string; spec: { name: string } }

/**
 * Has the core scan the network and find whatever answers, then checks and trusts each one named in
 * `trust`, as its sheet does, and moves each named in `blackHole` to the Black hole. Needs a session.
 */
async function scanAndTrust(testbed: Testbed, trust: string[], blackHole: string[] = []) {
  const { body: job } = await testbed.request('POST', '/api/v1/infrastructure/scan')
  const jobPath = `/api/v1/jobs/${(job as { id: string }).id}`
  await expect.poll(async () => ((await testbed.get(jobPath)).body as { status: { state: string } }).status.state).not.toBe('running')
  const items = ((await testbed.get('/api/v1/infrastructure')).body as { items: Item[] }).items
  for (const name of [...trust, ...blackHole]) {
    const found = items.find((i) => i.spec.name === name)!
    expect((await testbed.request('POST', `/api/v1/infrastructure/${found.id}/check`)).status).toBe(200)
    const spec = trust.includes(name) ? { trusted: true } : { trusted: true, group: 'black_hole' }
    expect((await testbed.request('PATCH', `/api/v1/infrastructure/${found.id}`, { spec })).status).toBe(200)
  }
}

/** Moves the device with this hardware address to `group`, as its sheet does. Needs a session. */
async function moveTo(testbed: Testbed, hardwareAddress: string, group: string) {
  const items = ((await testbed.get('/api/v1/devices')).body as { items: { id: string; status: { hardware_addresses: string[] } }[] }).items
  const found = items.find((d) => d.status.hardware_addresses.includes(hardwareAddress))!
  expect((await testbed.request('PATCH', `/api/v1/devices/${found.id}`, { spec: { group } })).status).toBe(200)
}

/** A switch or an access point answering SNMP, plugged into port `port` of the box. */
async function plugged(testbed: Testbed, kind: 'switch' | 'access-point', ipAddress: string, hardwareAddress: string, name: string, model: string, port: number) {
  await testbed.sim('snmp', kind, ipAddress, hardwareAddress, '--name', name, '--model', model, '--port', String(port))
}

/** A signed-in phone on the Network tab of an activated appliance. */
async function networkTab(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await expect(page.getByRole('heading', { name: 'Network', level: 1 })).toBeVisible()
  return page
}

/**
 * The household: the modem on port 1, the WAN; the desktop alone on port 2; the hall switch, set up
 * by hand and trusted, on port 3, with the printer on its port 2; the laptop and a computer's virtual
 * machine on port 4, behind something that doesn't say what it is: an inferred switch.
 */
async function household(testbed: Testbed): Promise<Page> {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.activate()
  await testbed.device(DESKTOP, 'desktop', 'home')
  await testbed.sim('lease', DESKTOP, '--port', '2')
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--port', '4')
  await testbed.sim('lease', A_VIRTUAL_MACHINE, '--hostname', 'build-vm', '--port', '4')
  await testbed.sim('lease', PRINTER, '--hostname', 'printer', '--on', HALL_SWITCH, '--port', '2')
  await testbed.sim('speed', '2', '1000', '--can', '1000')
  await scanAndTrust(testbed, ['hall-switch'])
  return networkTab(testbed)
}

test('the router is drawn with the Internet on its WAN port, and a device, a reported switch and an inferred switch on its ports', async ({ testbed }) => {
  const page = await household(testbed)

  await expect(path(page)).toHaveText('Router')
  await expect(reachable(internet(page))).toBeVisible()
  await expect(reachable(item(page, 'Router'))).toBeVisible()
  await expect(reachable(item(page, 'hall-switch'))).toBeVisible()
  await expect(item(page, 'Inferred switch on port 4')).toBeVisible()
  await expect(device(page, 'desktop')).toHaveText(/desktop.*Home/)
  // What is behind the hall switch and the inferred switch is folded away, counted.
  await expect(item(page, 'hall-switch').getByRole('button', { name: "Show what's on hall-switch" })).toHaveText('+1')
  await expect(item(page, 'Inferred switch on port 4').getByRole('button', { name: "Show what's on Inferred switch on port 4" })).toHaveText('+2')
  await expect(device(page, 'printer')).toHaveCount(0)
  await expect(device(page, 'laptop')).toHaveCount(0)

  // A device's sheet says where it is and how strongly it is kept apart there.
  await device(page, 'desktop').click()
  const sheet = page.getByRole('dialog', { name: 'desktop' })
  await expect(sheet.getByText('Router, port 2')).toBeVisible()
  await expect(sheet.getByText('Strong')).toBeVisible()
  await page.keyboard.press('Escape')

  // The router's own sheet lists its links, and shows the Settings tab.
  await item(page, 'Router').getByRole('button', { name: 'Router', exact: true }).click()
  const router = page.getByRole('dialog', { name: 'Router' })
  const links = router.getByRole('region', { name: 'Links' })
  await expect(links.getByRole('listitem').filter({ hasText: 'Port 1' })).toContainText('Internet')
  await expect(links.getByRole('listitem').filter({ hasText: 'Port 3' })).toContainText('hall-switch')
  await expect(links.getByRole('listitem').filter({ hasText: 'Port 4' })).toContainText('Inferred switch on port 4')
  await router.getByRole('button', { name: 'Settings' }).click()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  await expect(page).toHaveURL(/#settings$/)
})

test('a tap on a neighbour moves the scheme to it, with the way back on top; a neighbour unfolds in place', async ({ testbed }) => {
  const page = await household(testbed)

  await item(page, 'hall-switch').getByRole('button', { name: 'hall-switch', exact: true }).click()
  await expect(path(page)).toHaveText('Router›hall-switch')
  // What it hangs off is above it, and what hangs off it below; the Internet is the router's.
  await expect(item(page, 'Router')).toBeVisible()
  await expect(device(page, 'printer')).toBeVisible()
  await expect(internet(page)).toHaveCount(0)
  await expect(device(page, 'desktop')).toHaveCount(0)

  // The inferred switch is a neighbour of the router's: walk there through the router above.
  await item(page, 'Router').getByRole('button', { name: 'Router', exact: true }).click()
  await expect(path(page)).toHaveText('Router')
  await item(page, 'Inferred switch on port 4').getByRole('button', { name: 'Inferred switch on port 4', exact: true }).click()
  await expect(path(page)).toHaveText('Router›Inferred switch on port 4')
  await expect(device(page, 'laptop')).toBeVisible()
  await expect(device(page, 'build-vm')).toBeVisible()
  await item(page, 'Inferred switch on port 4').getByRole('button', { name: 'Inferred switch on port 4', exact: true }).click()
  await expect(page.getByRole('dialog', { name: 'Inferred switch on port 4' })).toContainText('unmanaged switch')
  await page.keyboard.press('Escape')

  // Back along the path, and the hall switch unfolded where it is.
  await path(page).getByRole('button', { name: 'Router' }).click()
  await expect(path(page)).toHaveText('Router')
  await item(page, 'hall-switch').getByRole('button', { name: "Show what's on hall-switch" }).click()
  await expect(device(page, 'printer')).toBeVisible()
  await expect(item(page, 'hall-switch').getByRole('button', { name: "Hide what's on hall-switch" })).toHaveAttribute('aria-expanded', 'true')
  await item(page, 'hall-switch').getByRole('button', { name: "Hide what's on hall-switch" }).click()
  await expect(device(page, 'printer')).toHaveCount(0)
})

test('the filters draw online, offline or all known devices, and hide an access group’s, but never a trusted switch', async ({ testbed }) => {
  const page = await household(testbed)
  // The virtual machine is a visitor's: offline, it stays.
  await moveTo(testbed, A_VIRTUAL_MACHINE, 'visitors')
  await testbed.sim('leave', A_VIRTUAL_MACHINE)
  await item(page, 'Inferred switch on port 4').getByRole('button', { name: "Show what's on Inferred switch on port 4" }).click()
  await expect(device(page, 'build-vm')).toBeVisible()
  const filters = page.getByRole('group', { name: 'Devices shown' })
  await expect(filters.getByRole('button', { name: 'All' })).toHaveAttribute('aria-pressed', 'true')

  await filters.getByRole('button', { name: 'Online' }).click()
  await expect(device(page, 'build-vm')).toHaveCount(0)
  await expect(device(page, 'laptop')).toBeVisible()
  await expect(device(page, 'desktop')).toBeVisible()

  await filters.getByRole('button', { name: 'Offline' }).click()
  await expect(device(page, 'build-vm')).toBeVisible()
  await expect(device(page, 'laptop')).toHaveCount(0)
  await expect(device(page, 'desktop')).toHaveCount(0)
  await expect(item(page, 'hall-switch')).toBeVisible()

  // The laptop, in Untrusted, leaves: hidden, even among the offline ones.
  await filters.getByRole('button', { name: 'All' }).click()
  await expect(device(page, 'laptop')).toBeVisible()
  await testbed.sim('leave', LAPTOP)
  await expect(device(page, 'laptop')).toHaveCount(0)
  await filters.getByRole('button', { name: 'Offline' }).click()
  await expect(device(page, 'build-vm')).toBeVisible()
  await expect(device(page, 'laptop')).toHaveCount(0)
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--port', '4')

  // Home's devices hidden: the desktop goes, Untrusted's stay, and so does every trusted switch.
  await filters.getByRole('button', { name: 'All' }).click()
  await filters.getByRole('button', { name: 'Home' }).click()
  await expect(filters.getByRole('button', { name: 'Home' })).toHaveAttribute('aria-pressed', 'false')
  await expect(device(page, 'desktop')).toHaveCount(0)
  await expect(device(page, 'laptop')).toBeVisible()
  await expect(item(page, 'hall-switch')).toBeVisible()
  await filters.getByRole('button', { name: 'Home' }).click()
  await expect(device(page, 'desktop')).toBeVisible()
})

test('each trusted switch and access point shows whether it is reachable, live, and one leaving and coming back shows', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 2)
  await plugged(testbed, 'access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2', 3)
  await plugged(testbed, 'switch', '127.0.3.12', '02:00:00:00:00:23', 'desk-switch', 'Example GS-5', 4)
  await testbed.answering('switch', '127.0.3.13', '02:00:00:00:00:24', 'old-switch', 'Example GS-4')
  await testbed.activate()
  // The desk switch is found but never trusted; the old one is trusted but in the Black hole: both
  // hang off the router with their group's pill.
  await scanAndTrust(testbed, ['hall-switch', 'attic-ap'], ['old-switch'])
  const page = await networkTab(testbed)

  for (const name of ['Router', 'hall-switch', 'attic-ap']) await expect(reachable(item(page, name))).toBeVisible()
  await expect(reachable(internet(page))).toBeVisible()
  await expect(reachable(item(page, 'desk-switch Untrusted'))).toBeVisible()
  await expect(reachable(item(page, 'old-switch Black hole'))).toBeVisible()

  await testbed.sim('leave', HALL_SWITCH)
  await expect(unreachable(item(page, 'hall-switch'))).toBeVisible()
  await expect(reachable(item(page, 'attic-ap'))).toBeVisible()

  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 2)
  await expect(reachable(item(page, 'hall-switch'))).toBeVisible()
})

test('a Wi-Fi device’s wire carries its signal as its access point tells it, and its sheet says it too', async ({ testbed }) => {
  // The attic access point on port 3, a RouterOS one that lists its Wi-Fi clients: the phone far off,
  // the tablet close by.
  const ATTIC_AP = '02:00:00:00:00:23'
  const [PHONE, TABLET] = ['02:00:00:00:00:05', '02:00:00:00:00:06']
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await plugged(testbed, 'access-point', '127.0.3.11', ATTIC_AP, 'attic-ap', 'Example AP-2', 3)
  await testbed.activate()
  await testbed.device(PHONE, 'phone', 'home')
  await testbed.sim('lease', PHONE, '--on', ATTIC_AP, '--signal', '-71')
  await testbed.sim('lease', TABLET, '--hostname', 'tablet', '--on', ATTIC_AP, '--signal', '-48')
  await scanAndTrust(testbed, ['attic-ap'])
  const page = await networkTab(testbed)

  await item(page, 'attic-ap').getByRole('button', { name: 'attic-ap', exact: true }).click()
  await expect(path(page)).toHaveText('Router›attic-ap')
  await expect(device(page, 'phone').getByRole('img', { name: 'Signal −71 dBm' })).toBeVisible()
  await expect(device(page, 'tablet').getByRole('img', { name: 'Signal −48 dBm' })).toBeVisible()
  // Their wires are solid blue, not dotted.
  await expect(page.locator(`svg polyline[stroke="${BLUE}"]`)).toHaveCount(2)
  await expect(page.locator('svg polyline[stroke-dasharray]')).toHaveCount(0)

  await device(page, 'phone').click()
  const sheet = page.getByRole('dialog', { name: 'phone' })
  await expect(sheet.getByText('attic-ap, Wi-Fi')).toBeVisible()
  await expect(sheet.getByText('−71 dBm')).toBeVisible()
  await page.keyboard.press('Escape')

  // The phone leaves: offline, its wire carries no signal.
  await testbed.sim('leave', PHONE)
  await expect(device(page, 'phone').getByRole('img', { name: /^Signal/ })).toHaveCount(0)
  await expect(device(page, 'tablet').getByRole('img', { name: 'Signal −48 dBm' })).toBeVisible()
})

test('the Internet follows the internet going down and coming back up', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await testbed.activate()
  const page = await networkTab(testbed)
  await expect(reachable(internet(page))).toBeVisible()

  await testbed.sim('internet', '2', 'down')
  await expect(unreachable(internet(page))).toBeVisible()

  await testbed.sim('internet', '2', 'up')
  await expect(reachable(internet(page))).toBeVisible()
})

test('the router is reachable while the page reaches the appliance, and nothing else is known meanwhile', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await testbed.activate()
  const page = await networkTab(testbed)
  await expect(reachable(item(page, 'Router'))).toBeVisible()

  await testbed.stopCore()
  await expect(unreachable(item(page, 'Router'))).toBeVisible()
  await expect(internet(page).getByRole('img', { name: 'Unknown' })).toBeVisible()

  await testbed.startCore()
  await expect(reachable(item(page, 'Router'))).toBeVisible()
  await expect(reachable(internet(page))).toBeVisible()
})

test('the owner walks from the router to a reported switch, the access point on its port and their devices: the links the router worked out, nothing to confirm', async ({ testbed }) => {
  // The household of #160: the hall switch on the box's port 4, the hall access point on its port 1,
  // the TV on its port 2, and the phone on the access point's Wi-Fi. The owner trusts the access
  // point first.
  const [HALL_AP, TV, PHONE] = ['02:00:00:00:00:22', '02:00:00:00:00:03', '02:00:00:00:00:05']
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 4)
  await testbed.sim('snmp', 'access-point', '127.0.3.11', HALL_AP, '--name', 'hall-ap', '--model', 'Example AP', '--on', HALL_SWITCH, '--port', '1')
  await testbed.activate()
  await testbed.sim('lease', TV, '--hostname', 'tv', '--on', HALL_SWITCH, '--port', '2')
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--on', HALL_AP, '--signal', '-48')
  await scanAndTrust(testbed, ['hall-ap', 'hall-switch'])
  const page = await networkTab(testbed)

  // On the router's port 4 the hall switch alone; the access point is behind it.
  await item(page, 'hall-switch').getByRole('button', { name: 'hall-switch', exact: true }).click()
  await expect(path(page)).toHaveText('Router›hall-switch')
  await expect(device(page, 'tv')).toBeVisible()
  await expect(item(page, 'hall-ap')).toBeVisible()
  await expect(page.locator('svg polyline[stroke-dasharray="6 4"]')).toHaveCount(0)

  // Its sheet: its uplink, port 8, on the router's port 4, and the access point on its port 1.
  await item(page, 'hall-switch').getByRole('button', { name: 'hall-switch', exact: true }).click()
  const links = page.getByRole('dialog', { name: 'hall-switch' }).getByRole('region', { name: 'Links' })
  const up = links.getByRole('listitem').filter({ hasText: 'Router, port 4' })
  await expect(up).toContainText('Port 8')
  await expect(up).toContainText("Heard on the router's own port")
  const ap = links.getByRole('listitem').filter({ hasText: 'hall-ap, port 1' })
  await expect(ap).toContainText('Port 1')
  await expect(ap).toContainText('From LLDP')
  await expect(links).not.toContainText('Not known')
  await expect(links.getByRole('button')).toHaveCount(0)
  await page.keyboard.press('Escape')

  await item(page, 'hall-ap').getByRole('button', { name: 'hall-ap', exact: true }).click()
  await expect(path(page)).toHaveText('Router›hall-switch›hall-ap')
  await expect(device(page, 'phone').getByRole('img', { name: 'Signal −48 dBm' })).toBeVisible()
})

test('Scan on the Network tab finds a switch plugged in after Activate, untrusted, whose sheet sets it up, checks it and trusts it; a printer it finds joins the devices in Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const page = await networkTab(testbed)
  const scan = page.getByRole('button', { name: 'Scan', exact: true })
  await expect(scan).toBeVisible()
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.answering('printer', '127.0.3.12', PRINTER, 'office-printer', 'Example LP-1')

  await scan.click()

  // Untrusted, it hangs off the router with the Untrusted pill, until it is trusted.
  const found = item(page, 'hall-switch Untrusted')
  await expect(found).toBeVisible()
  await expect(device(page, 'office-printer')).toContainText('Untrusted')
  await expect(scan, 'the scan has ended').toBeEnabled()

  // A tap opens its sheet: the hand-setup steps, then Check its settings, then Trust.
  await found.getByRole('button', { name: 'hall-switch Untrusted', exact: true }).click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await expect(sheet.getByRole('list', { name: 'Hand-setup steps' }).getByRole('listitem')).toHaveCount(7)
  await expect(sheet.getByRole('button', { name: 'Trust', exact: true })).toHaveCount(0)
  await sheet.getByRole('button', { name: 'Check its settings' }).click()
  await sheet.getByRole('button', { name: 'Trust', exact: true }).click()
  await expect(sheet.getByText(/^Trusted\./)).toBeVisible()
  await sheet.getByRole('button', { name: 'Done' }).click()

  // Trusted, it is reported: on the router's port 3, where it was heard.
  await expect(item(page, 'hall-switch')).toBeVisible()
  await expect(found).toHaveCount(0)
  await item(page, 'Router').getByRole('button', { name: 'Router', exact: true }).click()
  const links = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Links' })
  await expect(links.getByRole('listitem').filter({ hasText: 'Port 3' })).toContainText('hall-switch')
})

test('a switch moved to the Black hole stays on the scheme with its pill, the Black hole’s chip hides it, and its sheet takes it out again', async ({ testbed }) => {
  // The owner's case: a switch heard again after a Forget is new, in Untrusted, and the owner moves it
  // to the Black hole.
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await scanAndTrust(testbed, [])
  const page = await networkTab(testbed)
  const untrusted = item(page, 'hall-switch Untrusted')
  await untrusted.getByRole('button', { name: 'hall-switch Untrusted', exact: true }).click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await sheet.getByRole('button', { name: 'Move to the Black hole' }).click()
  await expect(sheet.getByText(/^In the Black hole\./)).toBeVisible()
  await page.keyboard.press('Escape')

  // It hangs off the router with no port, as an untrusted one does, with the Black hole's pill.
  const holed = item(page, 'hall-switch Black hole')
  await expect(holed).toBeVisible()
  await expect(untrusted).toHaveCount(0)
  await expect(path(page)).toHaveText('Router')

  const filters = page.getByRole('group', { name: 'Devices shown' })
  await filters.getByRole('button', { name: 'Black hole' }).click()
  await expect(holed).toHaveCount(0)
  await filters.getByRole('button', { name: 'Black hole' }).click()
  await expect(holed).toBeVisible()

  // A tap opens its sheet, which takes it out of the Black hole: back in Untrusted.
  await holed.getByRole('button', { name: 'hall-switch Black hole', exact: true }).click()
  await sheet.getByRole('button', { name: 'Take it out of the Black hole' }).click()
  await expect(sheet.getByRole('button', { name: 'Check its settings' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(untrusted).toBeVisible()
  await expect(holed).toHaveCount(0)
})

test('a switch nobody trusted is hidden while it is offline, and shows again once it is back; a device in Untrusted too', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--port', '2')
  await scanAndTrust(testbed, [])
  const page = await networkTab(testbed)
  const found = item(page, 'hall-switch Untrusted')
  await expect(found).toBeVisible()
  await expect(device(page, 'desktop')).toContainText('Untrusted')

  await testbed.sim('leave', HALL_SWITCH)
  await testbed.sim('leave', DESKTOP)
  await expect(found).toHaveCount(0)
  await expect(device(page, 'desktop')).toHaveCount(0)

  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--port', '2')
  await expect(found).toBeVisible()
  await expect(device(page, 'desktop')).toContainText('Untrusted')
})
