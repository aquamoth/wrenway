// The Network tab of the daily view at phone width: the network map, live (#169), a star of hubs with
// a fisheye focus. The router selected in the centre, with an interface circle on its rim for each
// port in use, the Internet on its WAN port's, and what is plugged into the others round it (a device
// alone, a reported switch, an inferred switch), everything behind them too; a tap on a hub selects it
// and slides it into the centre, a tap on the selected hub opens its sheet, and a drag settles on the
// hub nearest the centre; the funnel's filters pick which devices it draws, online ones at first
// (#171). The Internet, the router and each switch and access point keep the dot that says whether
// they are reachable. The owner walks the network along the links the router worked out, which
// nobody confirms or changes (#160); a device moved to another port of a switch, or onto one, is at
// its new port within seconds (#182). A Wi-Fi device's line, solid light blue, carries its signal, as
// its access point tells (#155, #166). A switch nobody trusted yet hangs where it was heard, greyed
// (#175), and trust goes outward from the router. A switch
// in the Black hole stays on the map where it was, greyed, with its group under its name, and its sheet
// takes it out again (what it cuts off: black-hole.spec.ts);
// a device in Untrusted, or a switch nobody trusted, is hidden while it is offline (#166). A switch's
// sheet has Untrust, no Forget: untrusted, its port is no trunk, Trust brings it back, and one that is
// gone goes from the map (#208). A hub's
// sheet shows its ports, opening on its link toward the router, and a cable is followed from it, or
// from a device's Connected to: the sheet switches and the map's focus moves (#172); the router's own
// ports show their traffic there while it is open, as a switch's do (#344). The
// household's Wi-Fi is on the Home tab (home-wifi.spec.ts). Where each item sits, where its
// interfaces go and where a badge fits are the unit tests' (src/pages/network/layout.test.ts,
// scene.test.ts).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const DESKTOP = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const A_VIRTUAL_MACHINE = '02:00:00:00:00:03'
const PRINTER = '02:00:00:00:00:04'
const HALL_SWITCH = '02:00:00:00:00:21'
/** Light blue, as a Wi-Fi line is drawn (`WIFI` in src/pages/network/shapes.ts). */
const WIFI = '#38bdf8'

const map = (page: Page) => page.getByRole('list', { name: 'Network' })
/** The item of the map named `name`: a switch, an access point or the router by its name (and its group, while it is apart), a device by its name and its group's. */
const item = (page: Page, name: string | RegExp) => map(page).getByRole('listitem').filter({ has: page.getByRole('button', { name, exact: true }) })
/** The hub named `name` (and its group, while it is apart), as a control. */
const hub = (page: Page, name: string) => map(page).getByRole('button', { name, exact: true })
const internet = (page: Page) => map(page).getByRole('listitem').filter({ hasText: 'Internet' })
const reachable = (place: ReturnType<typeof item>) => place.getByRole('img', { name: 'Reachable' })
const unreachable = (place: ReturnType<typeof item>) => place.getByRole('img', { name: 'Not reachable' })
const device = (page: Page, name: string) => map(page).getByRole('button', { name: new RegExp(`^${name} `) })
/** The selected hub, in the centre. */
const selected = (page: Page) => map(page).locator('[aria-current="true"]')
/** The ports with an interface circle on a hub's rim, by number, once they are `ports`. */
async function expectInterfaces(place: ReturnType<typeof item>, ports: string[]) {
  await expect.poll(async () => (await place.locator('text').filter({ hasText: /^\d+$/ }).allTextContents()).sort()).toEqual(ports)
}

/** The funnel right of the heading, which opens the filters; named "Filters, changed" while they aren't online devices only. */
const funnel = (page: Page) => page.getByRole('button', { name: /^Filters/ })

/** Opens the filters' sheet with the funnel. */
async function openFilters(page: Page) {
  await funnel(page).click()
  const sheet = page.getByRole('dialog', { name: 'Filters' })
  await expect(sheet).toBeVisible()
  return sheet
}

/** Has the map draw every device, offline ones too, as the filters' sheet does, and dismisses the sheet. */
async function showAll(page: Page) {
  const sheet = await openFilters(page)
  await sheet.getByRole('group', { name: 'Devices shown' }).getByRole('button', { name: 'All' }).click()
  await page.keyboard.press('Escape')
  await expect(sheet).toHaveCount(0)
}

/** Selects the hub named `name` with a tap, which slides it into the centre; a tap on it once it is selected would open its sheet. */
async function select(page: Page, name: string) {
  if ((await hub(page, name).getAttribute('aria-current')) !== 'true') await hub(page, name).click()
  await expect(selected(page)).toHaveAttribute('aria-label', name)
}

/** Where an element's middle is on the page. */
async function middle(locator: ReturnType<Page['locator']>) {
  const box = (await locator.boundingBox())!
  return { x: box.x + box.width / 2, y: box.y + box.height / 2 }
}

/**
 * Once the core has found each switch or access point named in `trust` (as it hears them), trusts and
 * checks each, as its sheet does, and trusts each named in `blackHole` and moves it to the Black
 * hole. Needs a session.
 */
async function trustFound(testbed: Testbed, trust: string[], blackHole: string[] = []) {
  for (const name of [...trust, ...blackHole]) {
    const found = await testbed.found(name)
    const spec = trust.includes(name) ? { trusted: true } : { trusted: true, black_hole: true }
    expect((await testbed.request('PATCH', `/api/v1/infrastructure/${found.id}`, { spec })).status).toBe(200)
    if (trust.includes(name)) {
      await testbed.setUpByHand(found.id)
      expect((await testbed.request('POST', `/api/v1/infrastructure/${found.id}/check`)).status).toBe(200)
    }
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
  await trustFound(testbed, ['hall-switch'])
  return networkTab(testbed)
}

test('the router is selected, with the Internet on its WAN port’s interface, and a device, a reported switch and an inferred switch on its others, and what is behind them', async ({ testbed }) => {
  const page = await household(testbed)

  await expect(selected(page)).toHaveAttribute('aria-label', 'Router')
  await expect(reachable(internet(page))).toBeVisible()
  await expect(reachable(item(page, 'Router'))).toBeVisible()
  // An interface circle for each port in use, none for the free one: the box has four, all in use here.
  await expectInterfaces(item(page, 'Router'), ['1', '2', '3', '4'])
  await expect(item(page, 'Inferred switch on port 4')).toBeVisible()
  await expect(device(page, 'desktop')).toHaveAttribute('aria-label', 'desktop Home')
  // Nothing folds away: what is behind the hall switch and the inferred switch is on the map, smaller.
  await expect(device(page, 'printer')).toBeVisible()
  await expect(device(page, 'laptop')).toBeVisible()
  await expect(device(page, 'build-vm')).toBeVisible()
  // The hall switch's interfaces: its uplink, port 8, and the printer's, port 2; of its eight ports, the rest are free.
  await select(page, 'hall-switch')
  await expect(reachable(item(page, 'hall-switch'))).toBeVisible()
  await expectInterfaces(item(page, 'hall-switch'), ['2', '8'])
  await select(page, 'Router')

  // A device's sheet says where it is and how strongly it is kept apart there.
  await device(page, 'desktop').click()
  const sheet = page.getByRole('dialog', { name: 'desktop' })
  await expect(sheet.getByText('Router, port 2')).toBeVisible()
  await expect(sheet.getByText('Strong')).toBeVisible()
  // Its address, with the copy icon after it, which copies the bare address.
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: testbed.url })
  await sheet.getByRole('button', { name: 'Copy address' }).click()
  const address = await page.evaluate(() => navigator.clipboard.readText())
  expect(address).toMatch(/^\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}$/)
  await expect(sheet.getByText(address, { exact: true })).toBeVisible()
  await page.keyboard.press('Escape')

  // The router's own sheet shows its ports, opening on the Internet's, and the Settings tab.
  await item(page, 'Router').getByRole('button', { name: 'Router', exact: true }).click()
  const router = page.getByRole('dialog', { name: 'Router' })
  await expect(router.getByRole('img', { name: 'Router', exact: true }), 'the logo, as on the map').toBeVisible()
  const ports = router.getByRole('region', { name: 'Ports' })
  await expect(ports.getByRole('button', { name: 'Port 1' })).toHaveAttribute('aria-pressed', 'true')
  await expect(ports.getByRole('button', { name: 'Port 1' }).getByRole('img', { name: 'Internet' })).toBeVisible()
  await expect(ports).toContainText('Port 1 · Internet')
  await ports.getByRole('button', { name: 'Port 3' }).click()
  await expect(ports).toContainText('Port 3 · hall-switch, port 8')
  // The inferred switch named as the map names it.
  await ports.getByRole('button', { name: 'Port 4' }).click()
  await expect(ports).toContainText('Port 4 · 2 devices')
  await expect(router.getByRole('region', { name: 'Links' })).toHaveCount(0)
  await router.getByRole('button', { name: 'Settings' }).click()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  await expect(page).toHaveURL(/#settings$/)
})

test('a tap on a hub selects it and slides it into the centre, a tap on the selected hub opens its sheet, and a drag settles on the hub nearest the centre', async ({ testbed }) => {
  const page = await household(testbed)
  const centre = await middle(page.locator('svg').filter({ has: map(page) }))
  const disc = (name: string) => item(page, name).locator('circle').first()

  await select(page, 'hall-switch')
  await expect.poll(async () => Math.hypot((await middle(disc('hall-switch'))).x - centre.x, (await middle(disc('hall-switch'))).y - centre.y)).toBeLessThan(15)
  // Selected, and so at full size; a tap again opens its sheet.
  await hub(page, 'hall-switch').click()
  await expect(page.getByRole('dialog', { name: 'hall-switch' })).toBeVisible()
  await page.keyboard.press('Escape')

  // The inferred switch is a hub too, named on the map by how many devices are behind it.
  await select(page, 'Inferred switch on port 4')
  await expect(item(page, 'Inferred switch on port 4')).toContainText('2 devices')
  await hub(page, 'Inferred switch on port 4').click()
  await expect(page.getByRole('dialog', { name: 'Inferred switch on port 4' })).toContainText('unmanaged switch')
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)

  // A drag that brings the router to the centre, the map moving with the finger: on letting go, the
  // router, nearest the centre, is selected.
  const finger = { ...centre }
  await page.mouse.move(finger.x, finger.y)
  await page.mouse.down()
  for (let i = 0; i < 30; i++) {
    const router = await middle(disc('Router'))
    const [dx, dy] = [centre.x - router.x, centre.y - router.y]
    if (Math.hypot(dx, dy) < 8) break
    finger.x += dx / 2
    finger.y += dy / 2
    await page.mouse.move(finger.x, finger.y, { steps: 3 })
  }
  await page.mouse.up()
  await expect(selected(page)).toHaveAttribute('aria-label', 'Router')
  // A drag is no tap: no sheet opens.
  await expect(page.getByRole('dialog')).toHaveCount(0)

  // Ctrl and the wheel zoom in, and the router stays selected.
  // Once it has slid into the centre, at full size.
  await expect.poll(async () => (await middle(disc('Router'))).x).toBeCloseTo(centre.x, 0)
  await page.waitForTimeout(400)
  const before = (await disc('Router').boundingBox())!.width
  await page.mouse.move(centre.x, centre.y)
  await page.keyboard.down('Control')
  await page.mouse.wheel(0, -400)
  await page.keyboard.up('Control')
  await expect.poll(async () => (await disc('Router').boundingBox())!.width).toBeGreaterThan(before * 1.15)
  await expect(selected(page)).toHaveAttribute('aria-label', 'Router')
})

test('the map draws online devices at first; the funnel’s sheet draws all of them or hides an access group’s, never a trusted switch, and a dot on the funnel says so', async ({ testbed }) => {
  const page = await household(testbed)
  // The virtual machine is a visitor's: offline, it isn't drawn at first.
  await moveTo(testbed, A_VIRTUAL_MACHINE, 'visitors')
  await expect(device(page, 'build-vm')).toBeVisible()
  await testbed.sim('leave', A_VIRTUAL_MACHINE)
  await expect(device(page, 'build-vm')).toHaveCount(0)
  await expect(funnel(page)).toHaveAccessibleName('Filters')
  await expect(funnel(page).locator('span')).toHaveCount(0)

  const sheet = await openFilters(page)
  const shown = sheet.getByRole('group', { name: 'Devices shown' })
  await expect(shown.getByRole('button', { name: 'Online' })).toHaveAttribute('aria-pressed', 'true')
  await shown.getByRole('button', { name: 'All' }).click()
  await expect(shown.getByRole('button', { name: 'All' })).toHaveAttribute('aria-pressed', 'true')
  await expect(device(page, 'build-vm')).toBeVisible()
  await expect(device(page, 'laptop')).toBeVisible()
  await expect(funnel(page)).toHaveAccessibleName('Filters, changed')

  // The laptop, in Untrusted, leaves: hidden, even with all devices drawn.
  await testbed.sim('leave', LAPTOP)
  await expect(device(page, 'laptop')).toHaveCount(0)
  await expect(device(page, 'build-vm')).toBeVisible()
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--port', '4')

  // Back to online ones: no dot. Home's devices hidden: the desktop goes, Untrusted's stay, and so does every trusted switch.
  await shown.getByRole('button', { name: 'Online' }).click()
  await expect(device(page, 'build-vm')).toHaveCount(0)
  await expect(funnel(page)).toHaveAccessibleName('Filters')
  const home = sheet.getByRole('switch', { name: 'Home' })
  await expect(home).toBeChecked()
  await home.click()
  await expect(home).not.toBeChecked()
  await expect(device(page, 'desktop')).toHaveCount(0)
  await expect(device(page, 'laptop')).toBeVisible()
  await expect(item(page, 'hall-switch')).toBeVisible()
  await expect(funnel(page)).toHaveAccessibleName('Filters, changed')

  // The filter stays once the sheet is dismissed, and the dot with it, until the switch is on again.
  await page.keyboard.press('Escape')
  await expect(sheet).toHaveCount(0)
  await expect(funnel(page).locator('span')).toBeVisible()
  await expect(device(page, 'desktop')).toHaveCount(0)
  await openFilters(page)
  await expect(home).not.toBeChecked()
  await home.click()
  await expect(device(page, 'desktop')).toBeVisible()
  await expect(funnel(page)).toHaveAccessibleName('Filters')
})

test('each trusted switch and access point shows whether it is reachable, live, and one leaving and coming back shows', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 2)
  await plugged(testbed, 'access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2', 3)
  await testbed.sim('snmp', 'access-point', '127.0.3.12', '02:00:00:00:00:23', '--name', 'desk-extender', '--model', 'Example AP-2', '--on', '02:00:00:00:00:22', '--signal', '-70')
  await testbed.answering('switch', '127.0.3.13', '02:00:00:00:00:24', 'old-switch', 'Example GS-4')
  await testbed.activate()
  // The desk extender, on the attic access point's Wi-Fi, is found but never trusted (#203): it hangs
  // off the access point, greyed, with nothing under its name (#175). The old switch, trusted by
  // cable, is in the Black hole: it hangs off the router with its group's mark.
  await trustFound(testbed, ['hall-switch', 'attic-ap'], ['old-switch'])
  const page = await networkTab(testbed)

  await expect(reachable(internet(page))).toBeVisible()
  // Each shows its name, and so its dot, while it is selected.
  for (const name of ['Router', 'hall-switch', 'attic-ap']) {
    await select(page, name)
    await expect(reachable(item(page, name))).toBeVisible()
  }
  // One apart opens its sheet as it is selected: there is nothing on it to look at.
  for (const name of ['desk-extender Untrusted', 'old-switch Black hole']) {
    await hub(page, name).click()
    await expect(page.getByRole('dialog', { name: name.split(' ')[0] })).toBeVisible()
    await page.keyboard.press('Escape')
    await expect(selected(page)).toHaveAttribute('aria-label', name)
    await expect(reachable(item(page, name))).toBeVisible()
  }
  await expect(item(page, 'desk-extender Untrusted')).not.toContainText('Untrusted')
  await expect(item(page, 'old-switch Black hole')).toContainText('Black hole')

  await select(page, 'hall-switch')
  await testbed.sim('leave', HALL_SWITCH)
  await expect(unreachable(item(page, 'hall-switch'))).toBeVisible()
  await select(page, 'attic-ap')
  await expect(reachable(item(page, 'attic-ap'))).toBeVisible()
  await select(page, 'hall-switch')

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
  await trustFound(testbed, ['attic-ap'])
  const page = await networkTab(testbed)

  await select(page, 'attic-ap')
  // Each on its own line, on a stretch of it clear of every name.
  await expect(item(page, 'phone Home').getByRole('img', { name: 'Signal −71 dBm' })).toBeVisible()
  await expect(item(page, 'tablet Untrusted').getByRole('img', { name: 'Signal −48 dBm' })).toBeVisible()
  // Their lines are solid light blue, not dotted; an access point's single port has no number.
  await expect(page.locator(`svg line[stroke="${WIFI}"]`)).toHaveCount(2)
  await expect(page.locator('svg line[stroke-dasharray]')).toHaveCount(0)
  await expectInterfaces(item(page, 'attic-ap'), [])

  await device(page, 'phone').click()
  const sheet = page.getByRole('dialog', { name: 'phone' })
  await expect(sheet.getByText('attic-ap, Wi-Fi')).toBeVisible()
  await expect(sheet.getByText('−71 dBm')).toBeVisible()
  await page.keyboard.press('Escape')

  // The phone leaves: offline, it is drawn once every device is, and its wire carries no signal.
  await showAll(page)
  await testbed.sim('leave', PHONE)
  await expect(item(page, 'phone Home').getByRole('img', { name: /^Signal/ })).toHaveCount(0)
  await expect(item(page, 'tablet Untrusted').getByRole('img', { name: 'Signal −48 dBm' })).toBeVisible()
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
  // the TV on its port 2, and the phone on the access point's Wi-Fi. The owner trusts the switch
  // first, then the access point behind it, as trust goes outward (#175).
  const [HALL_AP, TV, PHONE] = ['02:00:00:00:00:22', '02:00:00:00:00:03', '02:00:00:00:00:05']
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 4)
  await testbed.sim('snmp', 'access-point', '127.0.3.11', HALL_AP, '--name', 'hall-ap', '--model', 'Example AP', '--on', HALL_SWITCH, '--port', '1')
  await testbed.activate()
  await testbed.sim('lease', TV, '--hostname', 'tv', '--on', HALL_SWITCH, '--port', '2')
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--on', HALL_AP, '--signal', '-48')
  await trustFound(testbed, ['hall-switch', 'hall-ap'])
  const page = await networkTab(testbed)

  // On the router's port 4 the hall switch alone; the access point is behind it, on its port 1.
  await expectInterfaces(item(page, 'Router'), ['2', '4'])
  await select(page, 'hall-switch')
  await expect(device(page, 'tv')).toBeVisible()
  await expect(item(page, 'hall-ap')).toBeVisible()
  await expectInterfaces(item(page, 'hall-switch'), ['1', '2', '8'])
  await expect(page.locator('svg line[stroke-dasharray]')).toHaveCount(0)

  // Its sheet: its ports, opening on its port 8, on the router's port 4; the access point on its port 1, the TV on its port 2, its port 3 free.
  await hub(page, 'hall-switch').click()
  const ports = page.getByRole('dialog', { name: 'hall-switch' }).getByRole('region', { name: 'Ports' })
  await expect(ports.getByRole('button', { name: /^Port / })).toHaveCount(8)
  await expect(ports.getByRole('button', { name: 'Port 8' })).toHaveAttribute('aria-pressed', 'true')
  await expect(ports).toContainText('Port 8 · Router, port 4')
  await ports.getByRole('button', { name: 'Port 1' }).click()
  await expect(ports).toContainText('Port 1 · hall-ap, port 1')
  await expect(ports.getByRole('button', { name: 'Port 8' })).toHaveAttribute('aria-pressed', 'false')
  await ports.getByRole('button', { name: 'Port 2' }).click()
  await expect(ports).toContainText('Port 2 · tv')
  await ports.getByRole('button', { name: 'Port 3' }).click()
  await expect(ports).toContainText('Port 3 · Free')
  await page.keyboard.press('Escape')

  await select(page, 'hall-ap')
  await expect(item(page, 'phone Untrusted').getByRole('img', { name: 'Signal −48 dBm' })).toBeVisible()
})

test('a device moved to another port of a trusted switch, or onto it from an access point’s Wi-Fi, is at its new port within seconds (#182)', async ({ testbed }) => {
  // The hall switch on the box's port 4, the hall access point on its port 1, the TV on its port 2,
  // the console on its port 3, and the e-reader on the access point's Wi-Fi. The router hears nothing
  // new on its own port 4 when either moves: they ask for their addresses again.
  const [HALL_AP, TV, CONSOLE, E_READER] = ['02:00:00:00:00:22', '02:00:00:00:00:03', '02:00:00:00:00:04', '02:00:00:00:00:0a']
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 4)
  await testbed.sim('snmp', 'access-point', '127.0.3.11', HALL_AP, '--name', 'hall-ap', '--model', 'Example AP', '--on', HALL_SWITCH, '--port', '1')
  await testbed.activate()
  await testbed.sim('lease', TV, '--hostname', 'tv', '--on', HALL_SWITCH, '--port', '2')
  await testbed.sim('lease', CONSOLE, '--hostname', 'console', '--on', HALL_SWITCH, '--port', '3')
  await testbed.sim('lease', E_READER, '--hostname', 'e-reader', '--on', HALL_AP)
  await trustFound(testbed, ['hall-switch', 'hall-ap'])
  const page = await networkTab(testbed)
  await select(page, 'hall-switch')
  await expectInterfaces(item(page, 'hall-switch'), ['1', '2', '3', '8'])

  await testbed.sim('lease', TV, '--on', HALL_SWITCH, '--port', '7')
  await testbed.sim('lease', E_READER, '--on', HALL_SWITCH, '--port', '2')

  // Well before the next reading, two minutes on.
  await expectInterfaces(item(page, 'hall-switch'), ['1', '2', '3', '7', '8'])
  await hub(page, 'hall-switch').click()
  const ports = page.getByRole('dialog', { name: 'hall-switch' }).getByRole('region', { name: 'Ports' })
  await ports.getByRole('button', { name: 'Port 7' }).click()
  await expect(ports).toContainText('Port 7 · tv')
  await ports.getByRole('button', { name: 'Port 2' }).click()
  await expect(ports).toContainText('Port 2 · e-reader')
})

test('a cable is followed from a device’s Connected to and from a hub’s port panel: the sheet switches to what is at its other end and the map’s focus moves there', async ({ testbed }) => {
  const page = await household(testbed)
  const centre = await middle(page.locator('svg').filter({ has: map(page) }))
  const near = async (locator: ReturnType<Page['locator']>) => {
    const at = await middle(locator)
    return Math.hypot(at.x - centre.x, at.y - centre.y)
  }
  const ports = (name: string) => page.getByRole('dialog', { name }).getByRole('region', { name: 'Ports' })

  // From the desktop's Connected to, the router: its sheet opens on the desktop's port.
  await device(page, 'desktop').click()
  const desktop = page.getByRole('dialog', { name: 'desktop' })
  await expect(desktop.getByText('Router, port 2')).toBeVisible()
  await desktop.getByRole('button', { name: 'Router', exact: true }).click()
  await expect(ports('Router').getByRole('button', { name: 'Port 2' })).toHaveAttribute('aria-pressed', 'true')
  await expect(ports('Router')).toContainText('Port 2 · desktop · ')
  // In place of the desktop's, not over it.
  await expect(page.getByRole('dialog')).toHaveCount(1)

  // From the router's port 3, the hall switch: the map selects it, and its sheet opens on the port the cable arrives on, its port 8.
  await ports('Router').getByRole('button', { name: 'Port 3' }).click()
  await ports('Router').getByRole('button', { name: 'hall-switch', exact: true }).click()
  await expect(ports('hall-switch').getByRole('button', { name: 'Port 8' })).toHaveAttribute('aria-pressed', 'true')
  await expect(ports('hall-switch')).toContainText('Port 8 · Router, port 3')
  await expect(selected(page)).toHaveAttribute('aria-label', 'hall-switch')
  await expect.poll(() => near(item(page, 'hall-switch').locator('circle').first())).toBeLessThan(15)
  await expect(page.getByRole('dialog')).toHaveCount(1)

  // From its port 2, the printer: the map's focus moves onto the device, and its sheet says where it is.
  await ports('hall-switch').getByRole('button', { name: 'Port 2' }).click()
  await ports('hall-switch').getByRole('button', { name: 'printer', exact: true }).click()
  const printer = page.getByRole('dialog', { name: 'printer' })
  await expect(printer.getByText('hall-switch, port 2')).toBeVisible()
  await expect.poll(() => near(device(page, 'printer').locator('circle').first())).toBeLessThan(15)

  // And back the same way, to the hall switch's port 2.
  await printer.getByRole('button', { name: 'hall-switch', exact: true }).click()
  await expect(ports('hall-switch').getByRole('button', { name: 'Port 2' })).toHaveAttribute('aria-pressed', 'true')
  await expect(selected(page)).toHaveAttribute('aria-label', 'hall-switch')
  await expect(page.getByRole('dialog')).toHaveCount(1)
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('a switch plugged in after Activate waits for trust on the Network tab and on Home, which opens its sheet, and once trusted it has its hand-setup steps (#487); a printer joins the devices in Untrusted', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const page = await networkTab(testbed)
  await expect(page.getByRole('button', { name: 'Scan', exact: true }), 'there is no scan').toHaveCount(0)

  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.answering('printer', '127.0.3.12', PRINTER, 'office-printer', 'Example LP-1')

  // Nobody trusted it yet: greyed, on the router's port 3, where it was heard, which is no trunk.
  await expect(item(page, 'hall-switch Untrusted')).toBeVisible()
  expect(await trunks(testbed)).toEqual([])
  await expectInterfaces(item(page, 'Router'), ['1', '3'])
  await expect(device(page, 'office-printer')).toHaveAttribute('aria-label', 'office-printer Untrusted')

  // Home has it in a card of its own, which opens its sheet: Trust, and then it is to be set up by hand.
  const tab = (name: string) => page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name })
  await tab('Home').click()
  const card = page.getByRole('button', { name: /to trust/ })
  await expect(card).toContainText('1 switch to trusthall-switch')
  await expect(page.getByRole('button', { name: /1 untrusted device/ })).toContainText('office-printer')
  await card.click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('SetupNot trusted')
  await expect(sheet.getByRole('button', { name: 'Set up by hand' })).toHaveCount(0)
  await sheet.getByRole('button', { name: 'Trust', exact: true }).click()
  await expect.poll(() => trunks(testbed)).toEqual([3])
  await expect(sheet.getByRole('img', { name: 'Switch', exact: true })).toHaveCSS('filter', 'none')
  await expect(page.getByRole('button', { name: 'Trust', exact: true })).toHaveCount(0)
  await sheet.getByRole('button', { name: 'Set up by hand' }).click()
  const steps = page.getByRole('dialog', { name: 'Hand-setup steps' })
  await expect(steps.getByRole('listitem').last()).toHaveText(/^Management VLAN/)
  await expect(page.getByRole('link', { name: 'Open settings' })).toHaveAttribute('href', 'http://127.0.3.10')
  await expect(page.getByRole('button', { name: 'Check settings' })).toBeEnabled()
  await page.keyboard.press('Escape')
  await expect(steps).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(card).toHaveCount(0)
  await tab('Network').click()
  await expect(item(page, 'hall-switch')).toBeVisible()
  await select(page, 'Router')
  await hub(page, 'Router').click()
  const ports = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Ports' })
  await ports.getByRole('button', { name: 'Port 3' }).click()
  await expect(ports).toContainText('Port 3 · hall-switch')
  // The router's own address, with the copy icon after it, which copies the bare address.
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: testbed.url })
  const details = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Details' })
  await expect(details).toContainText(/Address192\.168\.\d{1,3}\.1$/)
  await details.getByRole('button', { name: 'Copy address' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toMatch(/^192\.168\.\d{1,3}\.1$/)
})

test('a switch moved to the Black hole stays on the map with its group under its name, the Black hole’s filter hides it, and its sheet takes it out again', async ({ testbed }) => {
  // A switch the owner trusted and then moves to the Black hole, which wins over trust.
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.trust('hall-switch')
  const page = await networkTab(testbed)
  const trusted = item(page, 'hall-switch')
  await select(page, 'hall-switch')
  await hub(page, 'hall-switch').click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await sheet.getByRole('button', { name: 'Move to the Black hole' }).click()
  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('SetupBlack hole')
  await page.keyboard.press('Escape')

  // It stays on port 3, where it was (#180), greyed, with the Black hole under its name.
  const holed = item(page, 'hall-switch Black hole')
  await expect(holed).toBeVisible()
  await expect(holed).toContainText('Black hole')
  await expect(trusted).toHaveCount(0)
  await expectInterfaces(item(page, 'Router'), ['1', '3'])

  // The Black hole's switch in the filters hides it, and shows it again.
  const filters = await openFilters(page)
  await filters.getByRole('switch', { name: 'Black hole' }).click()
  await expect(holed).toHaveCount(0)
  await filters.getByRole('switch', { name: 'Black hole' }).click()
  await expect(holed).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(filters).toHaveCount(0)

  // A tap opens its sheet, which takes it out of the Black hole: trusted again.
  await hub(page, 'hall-switch Black hole').click()
  await sheet.getByRole('button', { name: 'Take it out of the Black hole' }).click()
  await expect(sheet.getByRole('button', { name: 'Set up by hand' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(trusted).toBeVisible()
  await expect(holed).toHaveCount(0)
})

/** Where `control` sits on the page, once it is in view and nothing slides any more. */
const place = async (control: ReturnType<Page['locator']>) => {
  await expect(control).toBeInViewport()
  const now = async () => {
    await control.page().waitForFunction(() => document.getAnimations().length === 0)
    const box = await control.boundingBox()
    return box && { x: Math.round(box.x), y: Math.round(box.y) }
  }
  // Nothing slides before the sheet starts to, either: it is there once it stays there.
  let at = await now()
  await expect(async () => {
    const before = at
    await control.page().waitForTimeout(100)
    at = await now()
    expect(at).toEqual(before)
  }).toPass()
  return at
}

/** The box's ports the simulator was last handed as trunks: a reported switch or access point behind each. */
const trunks = async (testbed: Testbed) => (JSON.parse(await testbed.sim('show')) as { networks: { trunks: number[] } }).networks.trunks

test('a switch’s sheet has Untrust and no Forget: Untrust drops it back to the untrusted state, its port no trunk, and Trust brings it back (#208)', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.trust('hall-switch')
  await expect.poll(() => trunks(testbed)).toEqual([3])
  const page = await networkTab(testbed)
  await select(page, 'hall-switch')
  await hub(page, 'hall-switch').click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  const actions = sheet.getByRole('button', { name: /^(Move to the Black hole|Untrust|Forget this switch)$/ })
  await expect(actions).toHaveText(['Move to the Black hole', 'Untrust'])
  const byHand = sheet.getByRole('button', { name: 'Set up by hand' })
  const next = await place(byHand)

  await sheet.getByRole('button', { name: 'Untrust' }).click()

  // Untrusted: Trust where Set up by hand was, and Untrust away.
  const trust = sheet.getByRole('button', { name: 'Trust', exact: true })
  await expect(trust).toBeVisible()
  await expect(byHand).toHaveCount(0)
  await expect(actions).toHaveText(['Move to the Black hole'])
  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('SetupNot trusted')
  // The sheet may still slide to a new height as its details change.
  await expect.poll(() => place(trust)).toEqual(next)
  await expect(sheet.getByRole('img', { name: 'Switch, not trusted yet' })).toBeVisible()
  await expect.poll(() => trunks(testbed)).toEqual([])
  // A risky change, which this page confirms as it reaches the router: it stays.
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  expect(((await testbed.get('/api/v1/infrastructure')).body as { items: { spec: { trusted: boolean | null } }[] }).items.map((i) => i.spec.trusted)).toContain(false)
  await page.keyboard.press('Escape')
  await expect(item(page, 'hall-switch Untrusted')).toBeVisible()

  // Trust brings it back, trusted.
  await hub(page, 'hall-switch Untrusted').click()
  await trust.click()
  await expect(byHand).toBeVisible()
  await expect(actions).toHaveText(['Move to the Black hole', 'Untrust'])
  await expect.poll(() => trunks(testbed)).toEqual([3])
  await page.keyboard.press('Escape')
  await expect(item(page, 'hall-switch')).toBeVisible()
})

test('a switch that is gone, untrusted from its sheet, goes from the map (#208)', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.trust('hall-switch')
  // Unplugged for good: trusted, it stays on the map, offline.
  await testbed.sim('leave', HALL_SWITCH)
  const page = await networkTab(testbed)
  await expect(unreachable(item(page, 'hall-switch'))).toBeVisible()
  await select(page, 'hall-switch')
  await hub(page, 'hall-switch').click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })

  await sheet.getByRole('button', { name: 'Untrust' }).click()

  await expect(sheet.getByRole('button', { name: 'Trust', exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(item(page, /^hall-switch/)).toHaveCount(0)
})

test('an extender nobody trusted is hidden while it is offline, and shows again once it is back; a device in Untrusted too', async ({ testbed }) => {
  const [ATTIC_AP, EXTENDER] = ['02:00:00:00:00:22', '02:00:00:00:00:24']
  const extender = () => testbed.sim('snmp', 'access-point', '127.0.3.12', EXTENDER, '--name', 'hallway-extender', '--model', 'Example AP-2', '--on', ATTIC_AP, '--signal', '-67')
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await plugged(testbed, 'access-point', '127.0.3.11', ATTIC_AP, 'attic-ap', 'Example AP-2', 3)
  await extender()
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--port', '2')
  await testbed.found('hallway-extender')
  const page = await networkTab(testbed)
  const found = item(page, 'hallway-extender Untrusted')
  await expect(found).toBeVisible()
  await expect(device(page, 'desktop')).toHaveAttribute('aria-label', 'desktop Untrusted')
  // Every device drawn, offline ones too: the desktop is hidden all the same.
  await showAll(page)

  await testbed.sim('leave', EXTENDER)
  await testbed.sim('leave', DESKTOP)
  await expect(found).toHaveCount(0)
  await expect(device(page, 'desktop')).toHaveCount(0)

  await extender()
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--port', '2')
  await expect(found).toBeVisible()
  await expect(device(page, 'desktop')).toHaveAttribute('aria-label', 'desktop Untrusted')
})

test('a switch heard before Activate is on the Network tab after it, trusted by cable, with no scan', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 3)
  await testbed.found('hall-switch')

  await testbed.activate()
  const page = await networkTab(testbed)

  await expect(item(page, 'hall-switch')).toBeVisible()
  await expect(item(page, 'hall-switch Untrusted')).toHaveCount(0)
})

test('an access point’s sheet reads like a device’s, with its cable followed back, and lists its online Wi-Fi clients, each followed to on the map', async ({ testbed }) => {
  // The hall access point on port 1 of the hall switch, which is on the box's port 4. On its Wi-Fi the
  // phone close by, the tablet far off, and the laptop, which has left.
  const [HALL_AP, PHONE, TABLET, LAPTOP_ON_WIFI] = ['02:00:00:00:00:22', '02:00:00:00:00:05', '02:00:00:00:00:06', '02:00:00:00:00:07']
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await plugged(testbed, 'switch', '127.0.3.10', HALL_SWITCH, 'hall-switch', 'Example GS-8', 4)
  await testbed.sim('snmp', 'access-point', '127.0.3.11', HALL_AP, '--name', 'hall-ap', '--model', 'Example AP', '--on', HALL_SWITCH, '--port', '1')
  await testbed.activate()
  await testbed.device(PHONE, 'phone', 'home')
  await testbed.sim('lease', PHONE, '--on', HALL_AP, '--signal', '-48')
  await testbed.sim('lease', TABLET, '--hostname', 'tablet', '--on', HALL_AP, '--signal', '-71')
  await testbed.sim('lease', LAPTOP_ON_WIFI, '--hostname', 'laptop', '--on', HALL_AP)
  await trustFound(testbed, ['hall-switch', 'hall-ap'])
  const page = await networkTab(testbed)
  await select(page, 'hall-ap')
  await expect(device(page, 'laptop')).toBeVisible()
  await testbed.sim('leave', LAPTOP_ON_WIFI)

  // Its one port has no panel and no links: its sheet says where its cable leads, as a device's does.
  await hub(page, 'hall-ap').click()
  const sheet = page.getByRole('dialog', { name: 'hall-ap' })
  const details = sheet.getByRole('region', { name: 'Details' })
  await expect(details).toContainText('Connected tohall-switch, port 1')
  await expect(details).toContainText('StateOnline')
  await expect(details).toContainText('ModelExample AP')
  await expect(sheet.getByRole('region', { name: 'Links' })).toHaveCount(0)

  // Its Wi-Fi clients, online ones only, by name, each with its group and its signal.
  const clients = sheet.getByRole('region', { name: 'Wi-Fi clients' }).getByRole('button')
  await expect(clients).toHaveCount(2)
  await expect(clients.nth(0)).toContainText('phone')
  await expect(clients.nth(0)).toContainText('Home')
  await expect(clients.nth(0).getByRole('img', { name: 'Signal −48 dBm' })).toBeVisible()
  await expect(clients.nth(1)).toContainText('tablet')
  await expect(clients.nth(1)).toContainText('Untrusted')
  await expect(clients.nth(1).getByRole('img', { name: 'Signal −71 dBm' })).toBeVisible()

  // A tap on a client follows it: the map moves to the tablet, and the sheet is the tablet's.
  await clients.nth(1).click()
  await expect(page.getByRole('dialog', { name: 'tablet' })).toBeVisible()
  await expect(sheet).toHaveCount(0)
  const centre = await middle(page.locator('svg').filter({ has: map(page) }))
  const tablet = device(page, 'tablet').locator('circle').first()
  await expect.poll(async () => Math.hypot((await middle(tablet)).x - centre.x, (await middle(tablet)).y - centre.y)).toBeLessThan(15)
  await page.keyboard.press('Escape')

  // The switch's name follows the cable back: the switch is selected, and the sheet is its.
  await select(page, 'hall-ap')
  await hub(page, 'hall-ap').click()
  await sheet.getByRole('region', { name: 'Details' }).getByRole('button', { name: 'hall-switch' }).click()
  await expect(page.getByRole('dialog', { name: 'hall-switch' })).toBeVisible()
  // Its panel opens on the port the cable arrives on.
  await expect(page.getByRole('dialog', { name: 'hall-switch' }).getByRole('region', { name: 'Ports' }).getByRole('button', { name: 'Port 1' })).toHaveAttribute('aria-pressed', 'true')
  await expect(selected(page)).toHaveAttribute('aria-label', 'hall-switch')
})

test('a Wi-Fi extender hangs off the access point whose Wi-Fi it joined, on a Wi-Fi line with its signal; its sheet says so and its steps say extender mode, and the access point lists it as an extender', async ({ testbed }) => {
  // The living room access point on the box's port 3, with the phone on its Wi-Fi; the hallway
  // extender on its Wi-Fi at −67 dBm, with no cable, and the e-reader on the extender's own Wi-Fi.
  const [LIVING_ROOM_AP, EXTENDER, PHONE, E_READER] = ['02:00:00:00:00:22', '02:00:00:00:00:24', '02:00:00:00:00:05', '02:00:00:00:00:06']
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await plugged(testbed, 'access-point', '127.0.3.11', LIVING_ROOM_AP, 'living-room-ap', 'Example AP', 3)
  await testbed.sim('snmp', 'access-point', '127.0.3.12', EXTENDER, '--name', 'hallway-extender', '--model', 'Example AP-2', '--on', LIVING_ROOM_AP, '--signal', '-67')
  await testbed.activate()
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--on', LIVING_ROOM_AP, '--signal', '-48')
  await testbed.sim('lease', E_READER, '--hostname', 'e-reader', '--on', EXTENDER, '--signal', '-58')
  // Placed on the access point's Wi-Fi, the extender is reached over Wi-Fi (#203): it waits for the
  // owner's Trust, while the access point, reached by cable, is trusted from the start.
  const extender = await testbed.found('hallway-extender')
  const overWifi = async () => ((await testbed.get('/api/v1/links')).body as { items: { status: { source: string; ends: { item: string }[] } }[] }).items.some(({ status }) => status.source === 'wifi_client' && status.ends[1].item === extender.id)
  await expect.poll(overWifi).toBe(true)
  type Item = { spec: { trusted: boolean }; status: { over_wifi: boolean } }
  const trust = async (id: string) => (((await testbed.get(`/api/v1/infrastructure/${id}`)).body as Item))
  await expect.poll(async () => (await trust(extender.id)).spec.trusted).toBe(false)
  expect((await trust(extender.id)).status.over_wifi).toBe(true)
  expect((await trust((await testbed.found('living-room-ap')).id)).spec.trusted).toBe(true)
  await trustFound(testbed, ['living-room-ap', 'hallway-extender'])
  const page = await networkTab(testbed)

  // On the map: an access point hub on the living room AP's Wi-Fi, a solid light-blue line with its
  // signal, as are the phone's and the e-reader's.
  await select(page, 'living-room-ap')
  await expect(item(page, 'hallway-extender').getByRole('img', { name: 'Signal −67 dBm' })).toBeVisible()
  await expect(page.locator(`svg line[stroke="${WIFI}"]`)).toHaveCount(3)
  await expect(page.locator('svg line[stroke-dasharray]')).toHaveCount(0)
  await select(page, 'hallway-extender')
  await expect(item(page, 'e-reader Untrusted').getByRole('img', { name: 'Signal −58 dBm' })).toBeVisible()

  // Its sheet: connected over the living room AP's Wi-Fi, with its signal, and its own Wi-Fi clients.
  await hub(page, 'hallway-extender').click()
  const sheet = page.getByRole('dialog', { name: 'hallway-extender' })
  const details = sheet.getByRole('region', { name: 'Details' })
  await expect(details).toContainText('Connected toliving-room-ap, over Wi-Fi')
  await expect(details.getByRole('img', { name: 'Signal −67 dBm' })).toBeVisible()
  await expect(details).toContainText('StateOnline')
  await expect(details).toContainText('ModelExample AP-2')
  const clients = sheet.getByRole('region', { name: 'Wi-Fi clients' }).getByRole('button')
  await expect(clients).toHaveCount(1)
  await expect(clients.first()).toContainText('e-reader')
  // Its steps join the network's Wi-Fi in extender mode, with no trunk port.
  await sheet.getByRole('button', { name: 'Hand-setup steps' }).click()
  const steps = page.getByRole('dialog', { name: 'Hand-setup steps' }).getByRole('listitem')
  await expect(steps.filter({ hasText: 'Extender mode' })).toHaveText(
    "Extender mode: join the network's Wi-Fi as its uplink, with the LAN untagged (VLAN 1) and VLANs 10, 20, 30, 40 and 99 tagged carried over it.",
  )
  await expect(steps.filter({ hasText: 'trunk' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog', { name: 'Hand-setup steps' })).toHaveCount(0)

  // The access point's name follows back; its Wi-Fi clients list the extender first, as an extender.
  await details.getByRole('button', { name: 'living-room-ap' }).click()
  const ap = page.getByRole('dialog', { name: 'living-room-ap' })
  await expect(selected(page)).toHaveAttribute('aria-label', 'living-room-ap')
  const apClients = ap.getByRole('region', { name: 'Wi-Fi clients' }).getByRole('button')
  await expect(apClients).toHaveCount(2)
  await expect(apClients.nth(0)).toContainText('hallway-extender')
  await expect(apClients.nth(0)).toContainText('Extender')
  await expect(apClients.nth(0).getByRole('img', { name: 'Signal −67 dBm' })).toBeVisible()
  await expect(apClients.nth(1)).toContainText('phone')
  // A tap on it follows to the extender.
  await apClients.nth(0).click()
  await expect(page.getByRole('dialog', { name: 'hallway-extender' })).toBeVisible()
  await expect(selected(page)).toHaveAttribute('aria-label', 'hallway-extender')
})

test('a box with one port shows that port alone on its sheet, the Internet on it', async ({ testbed }) => {
  // A bare board (#271): one port with the modem in it, and a radio of its own.
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const page = await networkTab(testbed)

  await expect(reachable(internet(page))).toBeVisible()
  await item(page, 'Router').getByRole('button', { name: 'Router', exact: true }).click()
  const ports = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Ports' })
  await expect(ports.getByRole('button', { name: /^Port/ })).toHaveCount(1)
  await expect(ports.getByRole('button', { name: 'Port 1' })).toHaveAttribute('aria-pressed', 'true')
  await expect(ports.getByRole('button', { name: 'Port 1' }).getByRole('img', { name: 'Internet' })).toBeVisible()
  await expect(ports).toContainText('Internet')
})

test('the router’s port panel shows each of its own ports’ traffic while it is open: its lamp blinks, and its line says how much it carries (#344)', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--port', '2')
  await testbed.sim('speed', '2', '1000', '--can', '1000')
  await testbed.sim('port-traffic', '2', '37000000', '2000000')
  const page = await networkTab(testbed)

  await item(page, 'Router').getByRole('button', { name: 'Router', exact: true }).click()
  const ports = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Ports' })
  const port = ports.getByRole('button', { name: 'Port 2' })
  await port.click()
  // Read every 3 seconds while the panel is open: two readings tell a rate.
  await expect(port.locator('[data-traffic]')).toHaveAttribute('data-traffic', 'busy', { timeout: 20_000 })
  await expect(ports.getByText(/^Port 2 · .* · 37 \/ 1000 Mbit\/s$/)).toBeVisible()
  // A port that carries nothing has its traffic lamp dark.
  await expect(ports.getByRole('button', { name: 'Port 3' }).locator('[data-traffic]')).toHaveAttribute('data-traffic', 'idle')
})

test('the router’s port panel has a port’s link lamp dark with its cable out, the Internet’s too, and says so', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('speed', '1', '1000', '--can', '1000')
  await testbed.activate()
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--port', '2')
  await testbed.sim('speed', '2', '1000', '--can', '1000')
  const page = await networkTab(testbed)
  await item(page, 'Router').getByRole('button', { name: 'Router', exact: true }).click()
  const ports = page.getByRole('dialog', { name: 'Router' }).getByRole('region', { name: 'Ports' })
  const lamp = (port: number) => ports.getByRole('button', { name: `Port ${port}` }).locator('[data-link]')
  await expect(lamp(1)).toHaveAttribute('data-link', 'up')
  await expect(lamp(2)).toHaveAttribute('data-link', 'up')

  // Both cables are pulled: the NIC tells that no link is left, and the desktop is only missed later.
  await testbed.sim('unplug', '1')
  await testbed.sim('speed', '1', '--can', '1000')
  await testbed.sim('speed', '2', '--can', '1000')
  await expect(lamp(1)).toHaveAttribute('data-link', 'down')
  await expect(lamp(2)).toHaveAttribute('data-link', 'down')
  await expect(ports.getByText('Port 1 · Internet · Not connected')).toBeVisible()
  await ports.getByRole('button', { name: 'Port 2' }).click()
  await expect(ports.getByText('Port 2 · desktop · Not connected')).toBeVisible()
})

test('a device on the box’s own Wi-Fi hangs off the router on a Wi-Fi line, its sheet says so, and moved to another group it is made to join again (#275)', async ({ testbed }) => {
  // A bare board: one port with the modem in it, and a radio of its own, with the phone and the
  // tablet on its Wi-Fi.
  const [PHONE, TABLET] = ['02:00:00:00:00:05', '02:00:00:00:00:06']
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('join', PHONE)
  await testbed.sim('join', TABLET)
  await testbed.device(PHONE, 'phone')
  await testbed.device(TABLET, 'tablet')
  const page = await networkTab(testbed)

  // Each hangs off the router on a solid light-blue line of its own: two on a radio are no switch.
  await expect(item(page, 'phone Untrusted')).toBeVisible()
  await expect(item(page, 'tablet Untrusted')).toBeVisible()
  await expect(page.locator(`svg line[stroke="${WIFI}"]`)).toHaveCount(2)
  await expect(page.locator('svg line[stroke-dasharray]')).toHaveCount(0)
  await expect(map(page).getByRole('button', { name: /^Inferred switch/ })).toHaveCount(0)

  await device(page, 'phone').click()
  const sheet = page.getByRole('dialog', { name: 'phone' })
  await expect(sheet.getByText('Router, Wi-Fi')).toBeVisible()

  // Moved to Home, the box takes it off its Wi-Fi at once, and nobody else.
  const chooser = sheet.getByRole('radiogroup', { name: 'Access group' })
  await chooser.getByRole('radio', { name: 'Home' }).click()
  await expect(chooser.getByRole('radio', { name: 'Home' })).toBeChecked()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).dropped_from_wifi).toEqual([PHONE])
  await expect(item(page, 'phone Home')).toBeVisible()
})

test('an adopted switch that no longer answers once the router has started again stays where it was, offline, with everything behind it, while what is there still answers', async ({ testbed }) => {
  test.setTimeout(180_000)
  const [GS1900, GS108T, NWA] = ['02:00:00:00:00:41', '02:00:00:00:00:48', '02:00:00:00:00:61']
  type Item = { id: string; status: { hardware_address: string | null; adoptable: boolean; adoption: { state: string } | null } }
  const adopt = async (hardwareAddress: string, body: object) => {
    const found = async () => ((await testbed.get('/api/v1/infrastructure')).body as { items: Item[] }).items.find((i) => i.status.hardware_address === hardwareAddress)
    await expect.poll(async () => (await found())?.status.adoptable, { timeout: 60_000 }).toBe(true)
    const { id } = (await found())!
    await testbed.request('POST', `/api/v1/infrastructure/${id}/adopt`, body)
    await expect.poll(async () => (await found())?.status.adoption?.state, { timeout: 60_000 }).toBe('adopted')
    return id
  }
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await testbed.sim('gs1900', '127.0.3.41', GS1900, '--port', '1')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const names = { [await adopt(GS1900, {})]: 'hall-switch' }
  await testbed.sim('gs108t', '127.0.3.48', GS108T, '--on', GS1900, '--port', '6')
  names[await adopt(GS108T, {})] = 'desk-switch'
  await testbed.sim('zyxel-nwa', NWA, '--on', GS1900, '--port', '3', '--label', 'label-password')
  names[await adopt(NWA, { label_password: 'label-password' })] = 'hall-ap'
  for (const [id, name] of Object.entries(names)) await testbed.request('PATCH', `/api/v1/infrastructure/${id}`, { spec: { name } })
  await testbed.activate()
  await testbed.device(DESKTOP, 'desktop', 'home')
  await testbed.sim('lease', DESKTOP, '--on', GS108T, '--port', '2')
  const page = await networkTab(testbed)
  const unknown = map(page).getByRole('img', { name: 'Connection unknown' })
  await expect(device(page, 'desktop')).toBeVisible()
  await expect(unknown).toHaveCount(0, { timeout: 30_000 })

  // As after a power cut that one switch didn't come back from: the router hasn't heard it since it booted.
  await testbed.sim('leave', GS1900)
  expect((await testbed.request('POST', '/api/v1/system/restart')).status).toBe(202)
  await testbed.stopCore()
  // The box has booted once it holds nothing the core handed it.
  await expect.poll(async () => (JSON.parse(await testbed.sim('show')) as { networks?: object | null }).networks ?? null).toBeNull()
  await testbed.startCore()
  await page.reload()
  await expect(unreachable(item(page, 'hall-switch'))).toBeVisible()
  await expect(reachable(item(page, 'desk-switch'))).toBeVisible()
  await expect(reachable(item(page, 'hall-ap'))).toBeVisible()
  await expect(unknown).toHaveCount(0)
  await expectInterfaces(item(page, 'hall-switch'), ['10', '3', '6'])
  await device(page, 'desktop').click()
  await expect(page.getByRole('dialog', { name: 'desktop' })).toContainText('Connected todesk-switch, port 2')
  await page.keyboard.press('Escape')
  await select(page, 'hall-ap')
  await hub(page, 'hall-ap').click()
  await expect(page.getByRole('dialog', { name: 'hall-ap' })).toContainText('Connected tohall-switch, port 3')
})

test('a device the router can’t place is not on the Wi-Fi of the access point on its port: a question mark is on its line, and its sheet says Unknown', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await plugged(testbed, 'access-point', '127.0.3.12', '02:00:00:00:00:22', 'hall-ap', 'Example AP', 3)
  await testbed.activate()
  await testbed.device(DESKTOP, 'desktop', 'home')
  await trustFound(testbed, ['hall-ap'])
  await testbed.sim('lease', DESKTOP, '--port', '3')
  const page = await networkTab(testbed)
  await expect(map(page).getByRole('img', { name: 'Connection unknown' })).toHaveCount(1)
  await device(page, 'desktop').click()
  await expect(page.getByRole('dialog', { name: 'desktop' })).toContainText('Connected toUnknown')
  await page.keyboard.press('Escape')
  await select(page, 'hall-ap')
  await hub(page, 'hall-ap').click()
  await expect(page.getByRole('dialog', { name: 'hall-ap' }).getByRole('region', { name: 'Wi-Fi clients' })).toHaveCount(0)
})
