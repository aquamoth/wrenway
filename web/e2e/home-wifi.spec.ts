// The household's Wi-Fi on the Home tab (#157): joining it is what anyone wants most from the router,
// so it is a tile beside Family and History, there once there is Wi-Fi. The tile opens the Wi-Fi's
// sheet: the QR code a phone's camera joins with, the Wi-Fi's name, and its password with the copy
// icon right of it. The owner changes the name and the password
// there (#162), confirmed in the action bar, since a change disconnects every Wi-Fi device. An access
// point adopted after Activate is adopted once the Wi-Fi runs on it (#251); a change of the Wi-Fi
// then shows on its sheet as under way, not as a warning.
import type { Page } from '@playwright/test'
import { qrCode } from '../src/wifi/wifiCode'
import { expect, test, type Testbed } from './testbed'

type Wifi = { spec: { name: string; password: string } }

const tile = (page: Page) => page.getByRole('main').getByRole('button', { name: 'Wi-Fi', exact: true })
const sheet = (page: Page) => page.getByRole('dialog', { name: 'Wi-Fi' })

/** An activated appliance with the attic access point, trusted by cable from the moment it is found (#203), which brings the Wi-Fi in, and a signed-in phone. */
async function withWifi(testbed: Testbed): Promise<Page> {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  const ap = await testbed.found('attic-ap')
  // Brought in before Activate: after it, bringing it in is a revision of its own.
  await expect.poll(async () => ((await testbed.get('/api/v1/wifi')).body as Partial<Wifi> | null)?.spec, { message: 'the Wi-Fi is brought in' }).toBeTruthy()
  await testbed.activate()
  await testbed.setUpByHand(ap.id)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${ap.id}/check`)).status).toBe(200)
  return testbed.phone({ signedIn: true })
}

test('with no Wi-Fi, Home has no Wi-Fi tile', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  await expect(page.getByRole('main').getByRole('button', { name: 'History' })).toBeVisible()
  await expect(tile(page)).toHaveCount(0)
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Settings' }).click()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Wi-Fi name and password' })).toHaveCount(0)
})

test('only Home opens the Wi-Fi sheet, with the QR code, name and password visible', async ({ testbed }) => {
  const page = await withWifi(testbed)
  await page.goto('/')
  const { spec } = (await testbed.get('/api/v1/wifi')).body as Wifi

  await tile(page).click()

  await expect(sheet(page).getByRole('textbox', { name: 'Wi-Fi name' })).toHaveValue(spec.name)
  await expect(sheet(page).getByRole('textbox', { name: 'Wi-Fi password' })).toHaveValue(spec.password)
  // Joining and editing share the same sheet.
  await expect(sheet(page).getByText(/camera/i)).toHaveCount(0)
  await expect(sheet(page).getByRole('button', { name: 'Share' })).toHaveCount(0)

  // Characters the WIFI: format reserves are escaped in the code.
  await testbed.request('PATCH', '/api/v1/wifi', { spec: { name: 'Attic; Loft' } })
  await expect(sheet(page).getByRole('textbox', { name: 'Wi-Fi name' })).toHaveValue('Attic; Loft')
  const code = sheet(page).getByRole('img', { name: 'QR code to join Attic; Loft' })
  await expect(code.locator('path')).toHaveAttribute('d', qrCode(`WIFI:T:WPA;S:Attic\\; Loft;P:${spec.password};;`).path)

  await page.keyboard.press('Escape')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Network' }).click()
  await expect(page.getByRole('heading', { name: 'Network', level: 1 })).toBeVisible()
  await expect(page.getByRole('list', { name: 'Network' })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Wi-Fi settings' })).toHaveCount(0)
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Settings' }).click()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  await expect(page.getByRole('button', { name: 'Wi-Fi name and password' })).toHaveCount(0)
})

test('Home exposes both Wi-Fi edits and keeps them local until Change Wi-Fi', async ({ testbed }) => {
  const page = await withWifi(testbed)
  await page.goto('/')
  await tile(page).click()
  const { spec } = (await testbed.get('/api/v1/wifi')).body as Wifi
  const dialog = sheet(page)
  for (const [label, value] of [['Wi-Fi name', 'Library'], ['Wi-Fi password', 'a new passphrase']]) {
    const field = dialog.getByRole('textbox', { name: label })
    await expect(dialog.getByText(label, { exact: true })).toBeVisible()
    await dialog.getByRole('button', { name: `Edit ${label}` }).click()
    await expect(field).toBeFocused()
    await page.keyboard.type(value)
    await expect(field).toHaveValue(value)
  }
  await expect(dialog.getByText(/within 90 seconds/)).toBeInViewport()
  expect(((await testbed.get('/api/v1/wifi')).body as Wifi).spec).toEqual(spec)
  await dialog.getByRole('button', { name: 'Change Wi-Fi' }).click()
  await expect.poll(async () => ((await testbed.get('/api/v1/wifi')).body as Wifi).spec).toEqual({ name: 'Library', password: 'a new passphrase', on_screen: true, on_router: true })
  await page.keyboard.press('Escape')
  await expect(dialog).toHaveCount(0)
  await tile(page).click()
  await expect(dialog.getByRole('textbox', { name: 'Wi-Fi password' })).toHaveValue('a new passphrase')
  await expect(dialog.getByRole('img', { name: 'QR code to join Library' })).toBeVisible()
})

test('the copy icon right of the password copies it', async ({ testbed }) => {
  const page = await withWifi(testbed)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'])
  await page.goto('/')
  const { spec } = (await testbed.get('/api/v1/wifi')).body as Wifi
  await tile(page).click()

  await sheet(page).getByRole('button', { name: 'Copy password' }).click()

  await expect(sheet(page).getByRole('button', { name: 'Copied' })).toBeVisible()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(spec.password)
})

test('the owner renames the Wi-Fi and changes its password in place, confirmed in the action bar; the QR code follows', async ({ testbed }) => {
  const page = await withWifi(testbed)
  await page.goto('/')
  const { spec } = (await testbed.get('/api/v1/wifi')).body as Wifi
  await tile(page).click()
  const name = sheet(page).getByRole('textbox', { name: 'Wi-Fi name' })
  const password = sheet(page).getByRole('textbox', { name: 'Wi-Fi password' })
  const changeWifi = sheet(page).getByRole('button', { name: 'Change Wi-Fi', exact: true })
  const warning = sheet(page).getByText('If your connection uses Wi-Fi, even through an extender, reconnect with the new details. A direct cable can stay connected. Unless a signed-in device reaches Wrenway within 90 seconds, the change reverts.')

  // Nothing is saved while typing: the action bar offers the change, with one line on what it does.
  await expect(changeWifi).toHaveCount(0)
  await name.fill('Attic Loft')
  await expect(warning).toBeVisible()
  await expect(sheet(page).getByRole('img', { name: `QR code to join ${spec.name}` })).toBeVisible()
  expect(((await testbed.get('/api/v1/wifi')).body as Wifi).spec.name).toBe(spec.name)

  // Cancel puts back what is saved.
  await sheet(page).getByRole('button', { name: 'Cancel' }).click()
  await expect(name).toHaveValue(spec.name)
  await expect(changeWifi).toHaveCount(0)
  await expect(warning).toHaveCount(0)

  await name.fill('Attic Loft')
  await changeWifi.click()
  await expect(sheet(page).getByRole('img', { name: 'QR code to join Attic Loft' })).toBeVisible()
  await expect(changeWifi).toHaveCount(0)
  await expect(warning).toHaveCount(0)
  expect(((await testbed.get('/api/v1/wifi')).body as Wifi).spec).toEqual({ name: 'Attic Loft', password: spec.password, on_screen: true, on_router: true })

  // "New password" offers a suggestion from the appliance, saved only by Change Wi-Fi.
  await sheet(page).getByRole('button', { name: 'New password' }).click()
  await expect(password).not.toHaveValue(spec.password)
  await expect(warning).toBeVisible()
  const suggested = await password.inputValue()
  await changeWifi.click()
  await expect(changeWifi).toHaveCount(0)
  await expect(password).toHaveValue(suggested)
  expect(((await testbed.get('/api/v1/wifi')).body as Wifi).spec).toEqual({ name: 'Attic Loft', password: suggested, on_screen: true, on_router: true })
  const code = sheet(page).getByRole('img', { name: 'QR code to join Attic Loft' })
  await expect(code.locator('path')).toHaveAttribute('d', qrCode(`WIFI:T:WPA;S:Attic Loft;P:${suggested};;`).path)

  // Each change is a revision; rolling back to the one before them brings back the Wi-Fi as it was:
  // brought in before Activate, as the access point was found.
  await page.keyboard.press('Escape')
  await page.getByRole('main').getByRole('button', { name: 'History' }).click()
  const history = page.getByRole('dialog', { name: 'History' })
  await expect(history.getByRole('listitem').nth(0)).toContainText('Changed the Wi-Fi password')
  await expect(history.getByRole('listitem').nth(1)).toContainText('Renamed the Wi-Fi to "Attic Loft"')
  await expect(history.getByRole('listitem').nth(2)).toContainText('Revision 1 Activated')
  await history.getByRole('listitem').nth(2).getByRole('button').click()
  await page.getByRole('dialog', { name: 'Revision 1' }).getByRole('button', { name: 'Roll back to revision 1' }).click()
  await expect.poll(async () => ((await testbed.get('/api/v1/wifi')).body as Wifi).spec).toEqual(spec)
  await page.keyboard.press('Escape')
  await tile(page).click()
  await expect(name).toHaveValue(spec.name)
  await expect(password).toHaveValue(spec.password)
})

test('a Wi-Fi password the appliance refuses outlines its field red, and Change Wi-Fi says what it needs', async ({ testbed }) => {
  const page = await withWifi(testbed)
  await page.goto('/')
  const { spec } = (await testbed.get('/api/v1/wifi')).body as Wifi
  await tile(page).click()
  const password = sheet(page).getByRole('textbox', { name: 'Wi-Fi password' })

  await password.fill('short')
  await sheet(page).getByRole('button', { name: 'Change Wi-Fi', exact: true }).click()

  await expect(sheet(page).getByRole('button', { name: 'Change Wi-Fi · needs 8 to 63 characters' })).toBeDisabled()
  await expect(password).toHaveAttribute('aria-invalid', 'true')
  expect(((await testbed.get('/api/v1/wifi')).body as Wifi).spec).toEqual(spec)

  await password.fill('long enough now')
  await expect(password).toHaveAttribute('aria-invalid', 'false')
  await sheet(page).getByRole('button', { name: 'Change Wi-Fi', exact: true }).click()
  await expect.poll(async () => ((await testbed.get('/api/v1/wifi')).body as Wifi).spec.password).toBe('long enough now')
})

test('an access point adopted after Activate is adopted once the Wi-Fi runs on it, a change of the Wi-Fi is a task under way, not a warning, and unplugged it says nothing of its Wi-Fi', async ({ testbed }) => {
  await testbed.start()
  await testbed.zyxelNwa('02:00:00:00:00:61', 2, 'label-pass-61')
  // Found during setup it is trusted by cable (#203); heard only after Activate it would wait for trust (#487).
  const ap = await testbed.found('NWA50AX PRO 00:61')
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Network' }).click()
  // On the map, a tap centres the access point, and the next opens its sheet.
  const nwa = page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /NWA50AX PRO/ })
  await nwa.click()
  await expect(nwa).toHaveAttribute('aria-current', 'true')
  await nwa.click()
  const apSheet = page.getByRole('dialog')
  await apSheet.getByRole('textbox', { name: 'Password on its label' }).fill('label-pass-61')
  await apSheet.getByRole('button', { name: 'Adopt', exact: true }).click()
  await expect(apSheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  // Adopted only once its Wi-Fi runs: starting it was adoption's last step.
  const wifiOf = apSheet.getByRole('region', { name: 'Details' })
  await expect(wifiOf).toContainText('Wi-FiOn')
  type Item = { status: { adoption: { job: string; radio: { current: boolean } } } }
  type Job = { status: { steps: { label: string }[] } }
  const adopted = (await testbed.get(`/api/v1/infrastructure/${ap.id}`)).body as Item
  const job = (await testbed.get(`/api/v1/jobs/${adopted.status.adoption.job}`)).body as Job
  expect(job.status.steps.at(-1)?.label).toBe('Start the household Wi-Fi')
  // Its management stays on the LAN untagged, where its Wi-Fi is (#291): checked OK, with no anomaly.
  const check = async () => ((await testbed.get(`/api/v1/infrastructure/${ap.id}`)).body as { status: { check: string | null } }).status.check
  await expect.poll(check, { timeout: 30_000 }).toBe('passed')
  const { body: anomalies } = await testbed.get('/api/v1/anomalies')
  expect((anomalies as { items: { id: string }[] }).items.map((a) => a.id)).not.toContain(`management_vlan:${ap.id}`)

  // Renamed, it is updated on the access point: under way, in no warning's colour, until it runs.
  expect((await testbed.request('PATCH', '/api/v1/wifi', { spec: { name: 'Attic Loft' } })).status).toBe(200)
  const current = async () => ((await testbed.get(`/api/v1/infrastructure/${ap.id}`)).body as Item).status.adoption.radio.current
  await expect.poll(current, { timeout: 60_000 }).toBe(true)
  await expect(wifiOf).toContainText('Wi-FiOn')
  await expect(apSheet.getByText(/Couldn't update the Wi-Fi/)).toHaveCount(0)

  // Unplugged, it says Offline and nothing of its Wi-Fi (#260).
  await testbed.sim('leave', '02:00:00:00:00:61')
  await expect(wifiOf).toContainText('StateOffline', { timeout: 20_000 })
  await expect(wifiOf).toContainText('SetupAdopted ✓')
  await expect(apSheet.getByText(/Wi-Fi/)).toHaveCount(0)
})

test('the Wi-Fi sheet says what the built-in Wi-Fi of a radio that serves one network does and doesn’t do (#273)', async ({ testbed }) => {
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  await tile(page).click()

  const router = sheet(page).getByRole('status').filter({ hasText: 'Built-in Wi-Fi' })
  await expect(router).toHaveText('Built-in Wi-Fi serves only one network, shared across groups, without fast roaming.')
})

test('a switch on the Wi-Fi sheet takes the Wi-Fi off the router’s screen and shows it again, at once and with no confirm step (#308)', async ({ testbed }) => {
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await testbed.sim('upstream', '1', '--internet')
  const handed = async () => JSON.parse(await testbed.sim('show')).wifi
  await expect.poll(handed, 'the setup Wi-Fi, on the screen').toMatchObject({ name: null, on_screen: true })
  await testbed.activate()
  const { spec } = (await testbed.get('/api/v1/wifi')).body as Wifi
  await expect.poll(handed, 'the household’s, on the screen').toMatchObject({ name: spec.name, on_screen: true, on_router: true })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await tile(page).click()
  const onScreen = sheet(page).getByRole('switch', { name: "Show on the router's screen" })
  await expect(onScreen).toBeChecked()

  await onScreen.click()

  await expect(onScreen).not.toBeChecked()
  await expect.poll(handed).toMatchObject({ name: spec.name, on_screen: false })
  expect(((await testbed.get('/api/v1/wifi')).body as { spec: { on_screen: boolean } }).spec.on_screen).toBe(false)
  await expect(sheet(page).getByText(/within 90 seconds/)).toHaveCount(0)
  expect((await testbed.get('/api/v1/changesets/pending')).status).toBe(404)

  await onScreen.click()

  await expect(onScreen).toBeChecked()
  await expect.poll(handed).toMatchObject({ name: spec.name, on_screen: true, on_router: true })
})
