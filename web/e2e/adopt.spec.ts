// Adoption (#205), at phone width, from first boot's Your network step: a GS1900 as it comes from the
// factory (`wrenway-sim gs1900`, its SNMP agent and its web UI) is offered Adopt at the foot of its
// sheet, over Set up by hand; adopting it shows a ring of how far it is, ends "Adopted ✓" among its
// details, with the admin password the router gave it, masked until asked for, and the check that
// follows passes. An adopted one has only Un-adopt at its foot (#364), which leaves it as it is until it
// is adopted again. One set up already isn't offered: its sheet says to factory reset it, and a reset brings
// Adopt back. One the box hears only on its port, at no address, by its LLDP or its tagged frames
// (#207), is on the map, and its sheet says the same. A fresh OpenWrt switch, at its factory
// address (`wrenway-sim openwrt`, #213), is found there, adopted the same way, and shows its user, root.
// A Zyxel NWA at its factory settings (`wrenway-sim zyxel-nwa`, #251) is adopted with the password on
// its label: one it refused is refused again at once, without asking it, and its management stays
// on the LAN untagged (#291), as its hand-setup steps leave it (#292). While one is adopted, another
// waits for it, its Adopt grayed out (#354). A GS108T whose adoption failed halfway (#258) offers Try again, which
// goes on from where it failed and adopts it. An access point plugged in behind an adopted GS1900
// (#259) gets a trunk there from the router itself, with nothing to do by hand, and is offered Adopt.
// On an adopted GS1900 the owner turns PoE off and on per port from its port panel (#237), with a tap on
// the switch itself alone, and nothing on the sheet moves meanwhile (#364). From Activate on a new one
// waits for the owner's trust first (#487): Home names it, and its sheet has Trust, then Adopt there.
import type { Locator, Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const GS1900 = '02:00:00:00:00:41'

/** A signed-in phone on the Your network step, with the switch's sheet open once it was heard. */
async function sheetOf(testbed: Testbed): Promise<Page> {
  await testbed.gs1900('127.0.3.41', GS1900)
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const row = page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /GS1900/ })
  await expect(row).toBeVisible()
  await row.click()
  return page
}

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
/** The actions at the foot of a sheet that are for one state or another. */
const foot = (sheet: Locator) => sheet.getByRole('button', { name: /^(Adopt|Adopt again|Try again|Un-adopt|Set up by hand|Hand-setup steps|Check settings.*|Move to the Black hole|Untrust)$/ })
/** The sheet with an item's hand-setup steps, over its own. */
const handSetup = (page: Page) => page.getByRole('dialog', { name: 'Hand-setup steps' })

/** Waits until the router's check of the one with `hardware_address`, which follows its adoption, has passed. */
async function checked(testbed: Testbed, hardware_address: string) {
  type Item = { status: { hardware_address: string | null; check: string | null } }
  const check = async () => ((await testbed.get('/api/v1/infrastructure')).body as { items: Item[] }).items.find((i) => i.status.hardware_address === hardware_address)?.status.check
  await expect.poll(check, { timeout: 30_000 }).toBe('passed')
}

test('after Activate a new switch waits on Home: a tap opens its sheet, Trust, then Adopt in the same place (#487)', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('button', { name: /online/ })).toBeVisible()
  const card = page.getByRole('button', { name: /to trust/ })
  await expect(card).toHaveCount(0)

  await testbed.sim('gs1900', '127.0.3.41', GS1900, '--port', '3')
  await expect(card).toContainText(/^1 switch to trustGS1900/)
  await card.click()

  const sheet = page.getByRole('dialog', { name: /GS1900/ })
  await expect(foot(sheet)).toHaveText(['Move to the Black hole'])
  await sheet.getByRole('button', { name: 'Trust', exact: true }).click()
  await expect(foot(sheet)).toHaveText(['Adopt', 'Set up by hand', 'Move to the Black hole', 'Untrust'])
  await expect(card).toHaveCount(0)
  await button(page, 'Adopt').click()
  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('SetupAdopted ✓', { timeout: 60_000 })
})

test('a factory GS1900 is adopted from its sheet: a ring shows how far it is, its admin password shows only when asked, and its check passes', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: testbed.url })
  const sheet = page.getByRole('dialog')
  // Offered: Adopt, or its hand-setup steps, in a sheet of their own with Open settings and Check
  // settings. Nothing says it isn't set up as the steps have it, which it is not to be yet.
  const details = sheet.getByRole('region', { name: 'Details' })
  await expect(foot(sheet)).toHaveText(['Adopt', 'Set up by hand', 'Move to the Black hole', 'Untrust'])
  await expect(details).toContainText('SetupNot set up')
  await expect(details).not.toContainText('Admin password')
  await expect(sheet).not.toContainText('as the steps say')
  await button(page, 'Set up by hand').click()
  await expect(handSetup(page).getByRole('list', { name: 'Hand-setup steps' })).toBeVisible()
  await expect(handSetup(page).getByRole('link', { name: 'Open settings' })).toBeVisible()
  await expect(button(page, 'Check settings')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(handSetup(page)).toHaveCount(0)

  await button(page, 'Adopt').click()

  // A ring of how far it is, the step under way only on hover or a tap; no other action meanwhile.
  const ring = sheet.getByRole('progressbar', { name: 'Adopting' })
  await expect(ring).toBeVisible()
  await expect(ring).toHaveAttribute('aria-valuemax', '9')
  await expect(sheet.getByRole('tooltip')).toBeHidden()
  await ring.click()
  await expect(sheet.getByRole('tooltip')).toBeVisible()
  await expect(foot(sheet)).toHaveCount(0)
  await expect(details).toContainText('SetupAdopted ✓', { timeout: 60_000 })
  // The router is in control of it: nothing else is left to do to it (#364).
  await expect(foot(sheet)).toHaveText(['Un-adopt'])
  await expect(details).toContainText('Useradmin')
  // The admin password it was given, kept by the router, is in no status and not on the page until asked.
  type Item = { id: string; status: { hardware_address: string | null; adoption: object | null } }
  const { body } = await testbed.get('/api/v1/infrastructure')
  const item = (body as { items: Item[] }).items.find((i) => i.status.hardware_address === GS1900)!
  expect(item.status.adoption).not.toHaveProperty('admin_password')
  const { body: kept } = await testbed.get(`/api/v1/infrastructure/${item.id}/admin-password`)
  const password = (kept as { admin_password: string }).admin_password
  expect(password).toMatch(/^[a-z2-9]{16}$/)
  expect(await page.content()).not.toContain(password)
  // The copy icon copies it without showing it; the eye shows it, and hides it again.
  await sheet.getByRole('button', { name: 'Copy admin password' }).click()
  await expect(sheet.getByRole('button', { name: 'Copied' })).toBeVisible()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(password)
  expect(await page.content()).not.toContain(password)
  await sheet.getByRole('button', { name: 'Show admin password' }).click()
  await expect(sheet.getByText(password, { exact: true })).toBeVisible()
  await sheet.getByRole('button', { name: 'Hide admin password' }).click()
  await expect(sheet.getByText(password, { exact: true })).toHaveCount(0)
  // The router checked it as it would one set up by hand: every step reads back.
  await checked(testbed, GS1900)
})

test('an adopted GS1900 is un-adopted from its sheet once the owner confirms, keeps its password, and is adopted again as it is (#364)', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  const sheet = page.getByRole('dialog', { name: 'GS1900' })
  const details = sheet.getByRole('region', { name: 'Details' })
  await button(page, 'Adopt').click()
  await expect(details).toContainText('SetupAdopted ✓', { timeout: 60_000 })
  type Item = { id: string; status: { hardware_address: string | null; adoption: { state: string } | null } }
  const item = async () => ((await testbed.get('/api/v1/infrastructure')).body as { items: Item[] }).items.find((i) => i.status.hardware_address === GS1900)!
  const { id } = await item()
  const password = async () => ((await testbed.get(`/api/v1/infrastructure/${id}/admin-password`)).body as { admin_password: string }).admin_password
  const given = await password()

  // It asks first, and Cancel leaves it adopted.
  const dialog = page.getByRole('alertdialog', { name: 'Un-adopt GS1900?' })
  await button(page, 'Un-adopt').click()
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(details).toContainText('SetupAdopted ✓')

  await button(page, 'Un-adopt').click()
  await dialog.getByRole('button', { name: 'Un-adopt' }).click()

  await expect(details).toContainText('SetupUn-adopted')
  await expect(foot(sheet)).toHaveText(['Adopt again', 'Hand-setup steps', 'Move to the Black hole', 'Untrust'])
  // Its PoE is no longer the router's to set, and its admin password is still to be had.
  await expect(sheet.getByRole('switch')).toHaveCount(0)
  await sheet.getByRole('button', { name: 'Show admin password' }).click()
  await expect(sheet.getByText(given, { exact: true })).toBeVisible()

  await button(page, 'Adopt again').click()

  await expect(details).toContainText('SetupAdopted ✓')
  await expect(foot(sheet)).toHaveText(['Un-adopt'])
  expect(await password()).toBe(given)
  expect((await item()).status.adoption?.state).toBe('adopted')
})

test('a GS1900 set up already is not offered: its sheet says to factory reset it, and a reset brings Adopt back', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  const sheet = page.getByRole('dialog', { name: 'GS1900' })
  const reset = sheet.getByText('Factory reset the switch to adopt it.')
  await expect(button(page, 'Adopt')).toBeVisible()
  await expect(reset).toHaveCount(0)
  // Someone set it up by hand meanwhile: it answers another community besides public.
  await testbed.sim('community', GS1900, 'another-community', '--public')

  // A check, with its hand-setup steps, reads it again and finds it set up: no Adopt, and one line that says how to have it back.
  await button(page, 'Set up by hand').click()
  await button(page, 'Check settings').click()
  await expect(reset).toBeAttached()
  await expect(button(page, 'Adopt')).toHaveCount(0)

  // A reset (the simulator's power cycle brings back its factory settings), and a check offers Adopt again.
  await testbed.sim('power-cycle', GS1900)
  await page.getByRole('button', { name: /^Check (settings|again)/ }).click()
  await page.keyboard.press('Escape')
  await expect(button(page, 'Adopt')).toBeVisible({ timeout: 30_000 })
  await expect(reset).toHaveCount(0)
})

test('a switch the box hears only on its port, by its LLDP and its frames tagged on another VLAN, is on the map during setup, and its sheet says to factory reset it', async ({ testbed }) => {
  await testbed.start()
  // At no address: its management is on VLAN 10, which the box's port 3 doesn't carry (#207).
  await testbed.sim('unreachable', '02:00:00:00:00:43', '--port', '3', '--vlan', '10', '--name', 'hall-switch')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  const row = page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /hall-switch/ })
  await expect(row).toBeVisible()
  await row.click()

  const sheet = page.getByRole('dialog')
  await expect(sheet.getByText('Factory reset the switch to adopt it.')).toBeVisible()
  await expect(button(page, 'Adopt')).toHaveCount(0)
})

test('a switch the box hears only by its tagged frames is on the map too, named for its hardware address', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('unreachable', '02:00:00:00:00:44', '--port', '2', '--vlan', '4000', '--no-lldp')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /Switch 00:44/ }).click()

  await expect(page.getByRole('dialog').getByText('Factory reset the switch to adopt it.')).toBeVisible()
})

test('a fresh OpenWrt switch is found at its factory address, adopted from its sheet, shows its user root, and its check passes', async ({ testbed }) => {
  await testbed.start()
  // It sits at 192.168.1.1 and asks for no address: the core finds it there through the HAL (#213).
  await testbed.openwrt('02:00:00:00:00:31', 2)
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /Switch 00:31/ }).click()
  const sheet = page.getByRole('dialog')

  await button(page, 'Adopt').click()

  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  await expect(sheet.getByLabel('User', { exact: true })).toHaveText('root')
  await expect(sheet.getByRole('button', { name: 'Show admin password' })).toBeVisible()
  // Checked over its ubus at its lease, signed in as root over the certificate it showed when found.
  await checked(testbed, '02:00:00:00:00:31')
})

test('in a chain of fresh OpenWrt switches the one farther out says which to adopt first, and is offered once that one is adopted', async ({ testbed }) => {
  // Two finds, a burst toward each, an adoption and its check.
  await testbed.start()
  // The second behind the first's lan2 (#221): the core's bursts toward it cross that port.
  await testbed.openwrt('02:00:00:00:00:31', 2)
  await testbed.sim('openwrt', '02:00:00:00:00:32', '--on', '02:00:00:00:00:31', '--port', '2')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const sheet = page.getByRole('dialog')

  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /Switch 00:32/ }).click()
  await expect(sheet.getByText('Adopt Switch 00:31 first.')).toBeVisible({ timeout: 30_000 })
  await expect(button(page, 'Adopt')).toHaveAttribute('aria-disabled', 'true')
  await page.keyboard.press('Escape')

  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /Switch 00:31/ }).click()
  await button(page, 'Adopt').click()
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  await page.keyboard.press('Escape')

  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /Switch 00:32/ }).click()
  await expect(button(page, 'Adopt')).not.toHaveAttribute('aria-disabled', { timeout: 30_000 })
})

test('while one switch is adopted another on its own router port waits for it, and is offered once it is done', async ({ testbed }) => {
  await testbed.start()
  // One at a time (#354): each on a box port of its own, neither after the other. The GS108T's
  // adoption waits for it on the management network until its lease is released.
  const NETGEAR = '02:00:00:00:00:48'
  await testbed.sim('gs108t', '127.0.3.48', NETGEAR, '--port', '2', '--hold-lease')
  await testbed.openwrt('02:00:00:00:00:33', 3)
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const sheet = page.getByRole('dialog')
  const network = page.getByRole('list', { name: 'Network' })
  const adopt = button(page, 'Adopt')

  await network.getByRole('button', { name: /GS108T v1 00:48/ }).click()
  await adopt.click()
  await expect(sheet.getByRole('progressbar', { name: 'Adopting' })).toBeVisible()
  await page.keyboard.press('Escape')

  // The other switch's Adopt is grayed out, under what to wait for.
  await network.getByRole('button', { name: /Switch 00:33/ }).click()
  const wait = 'Wait while the router adopts GS108T v1 00:48.'
  await expect(sheet.getByText(wait)).toBeInViewport({ timeout: 30_000 })
  await expect(adopt).toBeInViewport()
  await expect(adopt).toHaveAttribute('aria-disabled', 'true')
  await expect(adopt).toHaveAccessibleDescription(wait)
  // Pressed while grayed out, it sends nothing (a click event, as Playwright's click waits until it is enabled).
  const sent: string[] = []
  page.on('request', (request) => {
    if (request.url().endsWith('/adopt')) sent.push(request.url())
  })
  await adopt.dispatchEvent('click')
  await expect(sheet.getByRole('progressbar', { name: 'Adopting' })).toHaveCount(0)
  await expect(sheet.getByText(wait)).toBeInViewport()
  expect(sent).toEqual([])

  // Once the GS108T is adopted, this one is offered as before.
  await testbed.sim('release-lease', NETGEAR)
  await expect(sheet.getByText(wait)).toHaveCount(0, { timeout: 60_000 })
  await expect(adopt).not.toHaveAttribute('aria-disabled')
  await expect(adopt).toBeInViewport()
})

test('a GS108T sharing a router port with an unreadable switch is reachable with unknown cabling during setup and after activation', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('unreachable', GS1900, '--port', '2', '--vlan', '4000', '--name', 'GS1900')
  await testbed.sim('gs108t', '127.0.3.48', '02:00:00:00:00:48', '--port', '2')
  await testbed.sim('lease', '02:00:00:00:00:03', '--hostname', 'desktop', '--port', '2')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const network = page.getByRole('list', { name: 'Network' })
  const row = (name: RegExp) => network.getByRole('listitem').filter({ has: page.getByRole('button', { name }) })
  const netgear = row(/GS108T v1/)
  const unknown = (name: RegExp) => row(name).getByRole('img', { name: 'Connection unknown' })
  await expect(netgear.getByRole('img', { name: 'Reachable', exact: true })).toBeVisible()
  await expect(unknown(/GS108T v1/)).toBeVisible()
  await expect(unknown(/GS1900/)).toHaveCount(0)
  await netgear.getByRole('button').click()
  await expect(page.getByRole('dialog').getByText(/GS1900/)).toBeVisible()
  await expect(button(page, 'Adopt')).toHaveAttribute('aria-disabled', 'true')
  await page.keyboard.press('Escape')
  await testbed.activate()
  await page.reload()
  await button(page, 'Network').click()
  await expect(unknown(/GS108T v1/)).toBeVisible()
  await expect(unknown(/desktop/)).toBeVisible()
})

test('a GS108T waits for the nearer switch and offers just Adopt before any failure', async ({ testbed }) => {
  await testbed.start()
  await testbed.gs1900('127.0.3.41', GS1900)
  await testbed.sim('gs108t', '127.0.3.48', '02:00:00:00:00:48', '--on', GS1900, '--port', '6')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const sheet = page.getByRole('dialog')
  const network = page.getByRole('list', { name: 'Network' })
  const netgear = network.getByRole('button', { name: /GS108T v1 00:48/ })
  await netgear.click()
  await expect(sheet.getByText('Adopt GS1900 first.')).toBeVisible({ timeout: 30_000 })
  await page.keyboard.press('Escape')
  await network.getByRole('button', { name: /GS1900/ }).click()
  await button(page, 'Adopt').click()
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  await page.keyboard.press('Escape')
  await netgear.click()
  await expect(button(page, 'Adopt')).not.toHaveAttribute('aria-disabled', { timeout: 30_000 })
  await expect(foot(sheet)).toHaveText(['Adopt', 'Set up by hand', 'Move to the Black hole', 'Untrust'])
  await button(page, 'Adopt').click()
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  await expect(sheet.getByLabel('User', { exact: true })).toHaveCount(0)
  await expect(button(page, 'Show admin password')).toBeVisible()
  await checked(testbed, '02:00:00:00:00:48')
})

test('a GS108T whose adoption failed is tried again from its sheet, from where it failed', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('gs108t', '127.0.3.49', '02:00:00:00:00:49', '--port', '2', '--ignore-station-once')
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /GS108T v1 00:49/ }).click()
  const sheet = page.getByRole('dialog')
  await button(page, 'Adopt').click()
  await expect(sheet.getByText(/Enable monitoring failed/)).toBeVisible({ timeout: 60_000 })
  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('SetupAdoption failed')
  await expect(button(page, 'Adopt')).toHaveCount(0)
  await button(page, 'Try again').click()
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  await expect(button(page, 'Try again')).toHaveCount(0)
  await checked(testbed, '02:00:00:00:00:49')
})

const NWA = '02:00:00:00:00:61'
const LABEL = 'label-pass-61'

test('a factory Zyxel NWA is adopted with the password on its label: one it refused is refused again at once, and its Wi-Fi starts at Activate', async ({ testbed }) => {
  await testbed.start()
  await testbed.zyxelNwa(NWA, 2, LABEL)
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /NWA50AX PRO/ }).click()
  const sheet = page.getByRole('dialog', { name: 'NWA50AX PRO 00:61' })
  const label = sheet.getByRole('textbox', { name: 'Password on its label' })

  // Set up by hand, too, its management stays on the LAN (#292): no management VLAN.
  await button(page, 'Set up by hand').click()
  const steps = handSetup(page).getByRole('list', { name: 'Hand-setup steps' }).getByRole('listitem')
  await expect(steps.last()).toHaveText('Leave it on DHCP: the router hands it an address and keeps track of it. A fixed address works too.')
  await expect(steps.filter({ hasText: 'Management VLAN' })).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(handSetup(page)).toHaveCount(0)

  // A wrong one: the access point says so, and Adopt is back with what to check.
  await label.fill('not-the-label')
  await button(page, 'Adopt').click()
  await expect(sheet.getByText(/it refused the password on its label/)).toBeVisible({ timeout: 60_000 })
  await expect(button(page, 'Adopt')).toBeVisible({ timeout: 30_000 })

  // The same again isn't sent: the access point would count it toward locking sign-in.
  await label.fill('not-the-label')
  await button(page, 'Adopt').click()
  await expect(page.getByText('That password was already refused. Check the label.')).toBeVisible()
  await expect(button(page, 'Adopt')).toBeVisible()

  await label.fill(LABEL)
  await button(page, 'Adopt').click()
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  await expect(sheet.getByRole('region', { name: 'Details' })).toContainText('Wi-FiStarts at Activate')

  // Managed on the LAN untagged, where it came from the factory (#291): no move, and no anomaly for it.
  type Item = { id: string; status: { hardware_address: string | null; check: string | null; adoption: { job: string } | null } }
  const nwa = async () => ((await testbed.get('/api/v1/infrastructure')).body as { items: Item[] }).items.find((i) => i.status.hardware_address === NWA)!
  await expect.poll(async () => (await nwa()).status.check, { timeout: 30_000 }).toBe('passed')
  const { id, status } = await nwa()
  const job = (await testbed.get(`/api/v1/jobs/${status.adoption!.job}`)).body as { status: { steps: { label: string }[] } }
  expect(job.status.steps.map((s) => s.label)).not.toContain('Move to management network')
  const { body: anomalies } = await testbed.get('/api/v1/anomalies')
  expect((anomalies as { items: { id: string }[] }).items.map((a) => a.id)).not.toContain(`management_vlan:${id}`)
})

test('an access point plugged in behind an adopted GS1900 gets a trunk there from the router itself and is offered Adopt', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  const sheet = page.getByRole('dialog')
  await button(page, 'Adopt').click()
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  await page.keyboard.press('Escape')

  // A Zyxel NWA at its factory settings on the switch's port 3.
  await testbed.sim('zyxel-nwa', NWA, '--on', GS1900, '--port', '3', '--label', LABEL)

  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /NWA50AX PRO/ }).click()
  await expect(button(page, 'Adopt')).toBeVisible()
  await expect(button(page, 'Adopt')).not.toHaveAttribute('aria-disabled', { timeout: 60_000 })
  // The switch's port 3 is a trunk, set by the router and read back so: nothing to do by hand.
  type Port = { port: number; role: string | null }
  type Item = { status: { hardware_address: string | null; ports: Port[]; adoption: { ports?: { updating: boolean; ports: number[] } } | null } }
  const { body } = await testbed.get('/api/v1/infrastructure')
  const switchItem = (body as { items: Item[] }).items.find((i) => i.status.hardware_address === GS1900)!
  expect(switchItem.status.ports.find((p) => p.port === 3)?.role).toBe('trunk')
  expect(switchItem.status.adoption?.ports).toEqual({ updating: false, ports: [] })
  const { body: anomalies } = await testbed.get('/api/v1/anomalies')
  expect((anomalies as { items: { status: { kind: string } }[] }).items.map((a) => a.status.kind)).not.toContain('vlan_settings')
})

/** From now on, notes at each frame where every part of `sheet` that has a place of its own is (`layouts`). */
const watchLayout = (sheet: Locator) =>
  sheet.evaluate((root) => {
    const seen = new Set<string>()
    ;(window as unknown as { layouts: Set<string> }).layouts = seen
    const note = () => {
      const parts = [...root.querySelectorAll('section, [role="group"], dl > div, input, button, [data-switch-has], [data-live-chart]')].filter((part) => !part.matches('[data-live-chart] dl > div'))
      seen.add(parts.map((part) => part.getBoundingClientRect()).map((r) => [r.x, r.y, r.width, r.height].map(Math.round).join()).join(' '))
      requestAnimationFrame(note)
    }
    requestAnimationFrame(note)
  })
/** Every layout `sheet` has had since `watchLayout`: one, if nothing moved. */
const layouts = (sheet: Locator) => sheet.evaluate(() => [...(window as unknown as { layouts: Set<string> }).layouts])

test('on an adopted GS1900 the owner turns PoE off and on per port from its port panel, at the switch itself alone, with nothing moving, and sees what each port powers', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  // A device that takes power, of class 4, on its port 3.
  await testbed.sim('poe', GS1900, '3', '4')
  const sheet = page.getByRole('dialog')
  await button(page, 'Adopt').click()
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })

  const ports = sheet.getByRole('group', { name: "GS1900's ports" })
  await ports.getByRole('button', { name: 'Port 3' }).click()
  const poe = sheet.getByRole('switch', { name: 'PoE on port 3' })
  await expect(poe).toBeChecked()
  await expect(sheet.getByText('Powering, class 4')).toBeVisible()
  // Its port's PoE lamp is lit while its PoE is on (#337, #341), and the switch's track says the switch has it on.
  const dot = ports.getByRole('button', { name: 'Port 3', exact: true }).locator('[data-poe]')
  await expect(dot).toHaveAttribute('data-poe', 'on')
  const track = sheet.locator('[data-switch-has]')
  await expect(track).toHaveAttribute('data-switch-has', 'on')

  // Its label and the rest of its line are for reading: a tap there turns nothing off (#364).
  await sheet.getByText('PoE', { exact: true }).click()
  await sheet.getByText('Powering, class 4').click()
  await expect(poe).toBeChecked()

  // From the tap on, until the switch has followed, nothing on the sheet moves but its lamp and its switch.
  await watchLayout(sheet)
  await poe.click()
  await expect(poe).not.toBeChecked()
  // Unlit at once, as the owner turned it, and steady once the switch has followed, when the track says so too.
  await expect(dot).toHaveAttribute('data-poe', 'off')
  await expect(track).toHaveAttribute('data-switch-has', 'off', { timeout: 30_000 })
  await expect(dot).not.toHaveAttribute('data-changing')

  await poe.click()
  await expect(poe).toBeChecked()
  await expect(sheet.getByText('Powering, class 4')).toBeVisible({ timeout: 30_000 })
  // No word beside the switch says what it shows, and nothing moved.
  await expect(sheet.getByText(/^(On|Off|Turning (on|off)…)$/)).toHaveCount(0)
  expect(await layouts(sheet)).toHaveLength(1)

  // A port without PoE has no PoE line, and no PoE lamp, but its link and traffic lamps; its line's room stays.
  await ports.getByRole('button', { name: 'Port 9' }).click()
  await expect(sheet.getByRole('switch', { name: /^PoE/ })).toHaveCount(0)
  await expect(ports.getByRole('button', { name: 'Port 9' }).locator('[data-poe]')).toHaveCount(0)
  await expect(ports.getByRole('button', { name: 'Port 9' }).locator('[data-link]')).toHaveCount(1)
  await expect(ports.getByRole('button', { name: 'Port 9' }).locator('[data-traffic]')).toHaveCount(1)
})

test('a switch’s port panel shows each port’s traffic while it is open: its lamp blinks, and its line says how much it carries, in this device’s unit (#340, #341)', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  await testbed.sim('traffic', GS1900, '3', '37000000', '2000000')
  const open = async () => {
    const sheet = page.getByRole('dialog')
    const port = sheet.getByRole('group', { name: "GS1900's ports" }).getByRole('button', { name: 'Port 3', exact: true })
    await port.click()
    return { sheet, port }
  }
  let { sheet, port } = await open()
  // Its chart is there with the panel, before any traffic is read, so it never comes in under a finger (#386).
  expect(await sheet.getByRole('region', { name: 'Ports' }).evaluate((ports) => ports.querySelectorAll('[data-live-chart]').length)).toBe(1)
  // Read every 3 seconds while the panel is open: two readings tell a rate.
  await expect(port.locator('[data-traffic]')).toHaveAttribute('data-traffic', 'busy', { timeout: 20_000 })
  await expect(sheet.getByText(/^Port 3 · .* · 37( \/ \d+)? Mbit\/s$/)).toBeVisible()
  // A port that carries nothing has its traffic lamp dark.
  await expect(sheet.getByRole('button', { name: 'Port 9' }).locator('[data-traffic]')).toHaveAttribute('data-traffic', 'idle')

  // This device set to MB/s.
  await page.evaluate(() => localStorage.setItem('wrenway.trafficUnit', 'MB/s'))
  await page.reload()
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /GS1900/ }).click()
  ;({ sheet, port } = await open())
  await expect(sheet.getByText(/^Port 3 · .* · 4\.6( \/ [\d.]+)? MB\/s$/)).toBeVisible({ timeout: 20_000 })
})
