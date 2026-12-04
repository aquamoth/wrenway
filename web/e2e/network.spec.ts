// The Network tab of the daily view at phone width: the wiring scheme of the box's ports, live. The
// router drawn large with the Internet on its WAN port and what is plugged into its LAN ports under
// it (a device alone, a reported switch, an inferred switch); a tap on a neighbour moves the scheme
// to it, and the path on top back; a neighbour's own neighbours unfold in place; filters pick which
// devices it draws. The Internet, the router and each switch and access point keep the dot that says
// whether they are reachable. The owner walks the network and confirms a dashed link, or changes one
// to where its cable really is (#149). A Wi-Fi device's wire carries its signal, as its access point
// tells (#155). Under the scheme, the household's Wi-Fi to share with a visitor. That
// no two cables cross, and each runs from its port to its neighbour's uplink, is the layout's unit
// tests' (src/pages/network/layout.test.ts).
import type { Page } from '@playwright/test'
import { qrCode } from '../src/pages/network/wifiCode'
import { expect, test, type Testbed } from './testbed'

const DESKTOP = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const A_VIRTUAL_MACHINE = '02:00:00:00:00:03'
const PRINTER = '02:00:00:00:00:04'
const HALL_SWITCH = '02:00:00:00:00:21'
const DESK_SWITCH = '02:00:00:00:00:22'

const scheme = (page: Page) => page.getByRole('list', { name: 'Network' })
/** The item of the scheme named `name`: a switch, an access point or the router by its name, a device by its name and its group's. */
const item = (page: Page, name: string | RegExp) => scheme(page).getByRole('listitem').filter({ has: page.getByRole('button', { name, exact: true }) })
const internet = (page: Page) => scheme(page).getByRole('listitem').filter({ hasText: 'Internet' })
const reachable = (place: ReturnType<typeof item>) => place.getByRole('img', { name: 'Reachable' })
const unreachable = (place: ReturnType<typeof item>) => place.getByRole('img', { name: 'Not reachable' })
const device = (page: Page, name: string) => scheme(page).getByRole('button', { name: new RegExp(`^${name} `) })
const path = (page: Page) => page.getByRole('navigation', { name: 'Path' })
const wifiSection = (page: Page) => page.getByRole('region', { name: 'Wi-Fi' })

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

test('the filters draw online, offline or all known devices, and hide an access group’s, but never a switch', async ({ testbed }) => {
  const page = await household(testbed)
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

  // Home's devices hidden: the desktop goes, Untrusted's stay, and so does every switch.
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
  // The desk switch is found but never trusted; the old one is trusted but in the Black hole.
  await scanAndTrust(testbed, ['hall-switch', 'attic-ap'], ['old-switch'])
  const page = await networkTab(testbed)

  for (const name of ['Router', 'hall-switch', 'attic-ap']) await expect(reachable(item(page, name))).toBeVisible()
  await expect(reachable(internet(page))).toBeVisible()
  await expect(item(page, 'desk-switch')).toHaveCount(0)
  await expect(item(page, 'old-switch')).toHaveCount(0)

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

test('with no Wi-Fi there is no Wi-Fi section', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await networkTab(testbed)

  await expect(item(page, 'Router')).toBeVisible()
  await expect(wifiSection(page)).toHaveCount(0)
})

test('the Wi-Fi shows its name and password with a QR code to join it, live, and Share hands both to the share sheet', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await testbed.activate()
  await scanAndTrust(testbed, ['attic-ap'])
  const page = await testbed.phone({ signedIn: true })
  // A phone whose browser has a share sheet.
  await page.addInitScript(() => {
    const shared: ShareData[] = []
    Object.assign(window, { shared })
    Object.defineProperty(navigator, 'share', { value: async (data: ShareData) => void shared.push(data) })
  })
  await page.goto('/#network')
  const { spec } = (await testbed.get('/api/v1/wifi')).body as { spec: { name: string; password: string } }
  const section = wifiSection(page)
  await expect(section.getByText(spec.name, { exact: true })).toBeVisible()
  await expect(section.getByText(spec.password, { exact: true })).toBeVisible()

  // Characters the WIFI: format reserves are escaped in the code.
  await testbed.request('PATCH', '/api/v1/wifi', { spec: { name: 'Attic; Loft' } })
  await expect(section.getByText('Attic; Loft', { exact: true })).toBeVisible()
  const code = section.getByRole('img', { name: 'QR code to join Attic; Loft' })
  await expect(code.locator('path')).toHaveAttribute('d', qrCode(`WIFI:T:WPA;S:Attic\\; Loft;P:${spec.password};;`).path)

  await section.getByRole('button', { name: 'Share' }).click()
  await expect.poll(() => page.evaluate(() => (window as unknown as { shared: ShareData[] }).shared)).toEqual([
    { title: 'Attic; Loft', text: `Wi-Fi: Attic; Loft\nPassword: ${spec.password}` },
  ])
})

test('where the browser has no share sheet, the Wi-Fi password is copied instead', async ({ testbed }) => {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await testbed.activate()
  await scanAndTrust(testbed, ['attic-ap'])
  const page = await testbed.phone({ signedIn: true })
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.addInitScript(() => Object.defineProperty(navigator, 'share', { value: undefined }))
  await page.goto('/#network')
  const { spec } = (await testbed.get('/api/v1/wifi')).body as { spec: { password: string } }

  await wifiSection(page).getByRole('button', { name: 'Copy password' }).click()

  await expect(wifiSection(page).getByRole('button', { name: 'Copied' })).toBeVisible()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(spec.password)
})

test('the owner walks from the router to a reported switch and its devices, confirms a dashed link, and corrects another', async ({ testbed }) => {
  // The household, and the desk switch, reported too, on the hall switch's port 5, which the two say
  // over LLDP; the owner knows its cable is on the hall switch's port 6.
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.sim('snmp', 'switch', '127.0.3.12', DESK_SWITCH, '--name', 'desk-switch', '--model', 'Example GS-8', '--on', HALL_SWITCH, '--port', '5')
  await testbed.activate()
  await testbed.sim('lease', PRINTER, '--hostname', 'printer', '--on', HALL_SWITCH, '--port', '2')
  await scanAndTrust(testbed, ['hall-switch', 'desk-switch'])
  const page = await networkTab(testbed)
  const dashed = page.locator('svg polyline[stroke-dasharray="6 4"]')

  // Nobody confirmed the hall switch's cable: dashed.
  await expect(item(page, 'hall-switch')).toBeVisible()
  await expect(dashed).toHaveCount(1)
  await item(page, 'hall-switch').getByRole('button', { name: 'hall-switch', exact: true }).click()
  await expect(path(page)).toHaveText('Router›hall-switch')
  await expect(device(page, 'printer')).toBeVisible()
  await expect(item(page, 'desk-switch')).toBeVisible()
  // Its cable to the router above, and the desk switch's below: both dashed.
  await expect(dashed).toHaveCount(2)

  // Its sheet: its way up, heard on the router's own port, confirmed.
  await item(page, 'hall-switch').getByRole('button', { name: 'hall-switch', exact: true }).click()
  const hall = page.getByRole('dialog', { name: 'hall-switch' })
  const up = hall.getByRole('region', { name: 'Links' }).getByRole('listitem').filter({ hasText: 'Router, port 3' })
  await expect(up).toContainText("Heard on the router's own port")
  await up.getByRole('button', { name: 'Confirm' }).click()
  await expect(up.getByRole('button', { name: 'Confirm' })).toHaveCount(0)
  await expect(up.getByRole('button', { name: 'Change' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(dashed).toHaveCount(1)

  // The desk switch's: from LLDP, on port 5. Change it to port 6, which is where its cable is.
  await item(page, 'desk-switch').getByRole('button', { name: 'desk-switch', exact: true }).click()
  await expect(path(page)).toHaveText('Router›hall-switch›desk-switch')
  await item(page, 'desk-switch').getByRole('button', { name: 'desk-switch', exact: true }).click()
  const desk = page.getByRole('dialog', { name: 'desk-switch' })
  const deskUp = desk.getByRole('region', { name: 'Links' }).getByRole('listitem').filter({ hasText: 'hall-switch' })
  await expect(deskUp).toContainText('hall-switch, port 5')
  await expect(deskUp).toContainText('From LLDP')
  await deskUp.getByRole('button', { name: 'Change' }).click()
  const change = page.getByRole('dialog', { name: 'Change link' })
  const hallPorts = change.getByRole('radiogroup', { name: 'hall-switch' })
  await expect(hallPorts.getByRole('radio', { name: 'Port 5' })).toHaveAttribute('aria-checked', 'true')
  await hallPorts.getByRole('radio', { name: 'Port 6' }).click()
  await expect(hallPorts.getByRole('radio', { name: 'Port 6' })).toHaveAttribute('aria-checked', 'true')
  await page.keyboard.press('Escape')
  await expect(deskUp).toContainText('hall-switch, port 6')
  await expect(deskUp).toContainText('Set by hand')
  await expect(deskUp.getByRole('button', { name: 'Confirm' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(dashed).toHaveCount(0)

  // The router keeps it, whatever the desk switch says over LLDP.
  const { body } = await testbed.get('/api/v1/links')
  const links = (body as { items: { id: string; spec: { confirmed: boolean }; status: { source: string } }[] }).items
  expect(links.map((l) => [l.status.source, l.spec.confirmed])).toEqual([
    ['box_port', true],
    ['by_hand', true],
  ])
})
