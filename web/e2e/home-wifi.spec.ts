// The household's Wi-Fi on the Home tab (#157): joining it is what anyone wants most from the router,
// so it is a tile beside Family and History, there once there is Wi-Fi. The tile opens the Wi-Fi's
// sheet: the QR code a phone's camera joins with, the Wi-Fi's name, and its password with the copy
// icon right of it. The Network tab no longer has it.
import type { Page } from '@playwright/test'
import { qrCode } from '../src/wifi/wifiCode'
import { expect, test, type Testbed } from './testbed'

type Wifi = { spec: { name: string; password: string } }

const tile = (page: Page) => page.getByRole('main').getByRole('button', { name: 'Wi-Fi', exact: true })
const sheet = (page: Page) => page.getByRole('dialog', { name: 'Wi-Fi' })

/** An activated appliance with the attic access point trusted, which brings the Wi-Fi in, and a signed-in phone. */
async function withWifi(testbed: Testbed): Promise<Page> {
  await testbed.start()
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await testbed.activate()
  const { body: job } = await testbed.request('POST', '/api/v1/infrastructure/scan')
  const jobPath = `/api/v1/jobs/${(job as { id: string }).id}`
  await expect.poll(async () => ((await testbed.get(jobPath)).body as { status: { state: string } }).status.state).not.toBe('running')
  const items = ((await testbed.get('/api/v1/infrastructure')).body as { items: { id: string; spec: { name: string } }[] }).items
  const ap = items.find((i) => i.spec.name === 'attic-ap')!
  expect((await testbed.request('POST', `/api/v1/infrastructure/${ap.id}/check`)).status).toBe(200)
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${ap.id}`, { spec: { trusted: true } })).status).toBe(200)
  return testbed.phone({ signedIn: true })
}

test('with no Wi-Fi, Home has no Wi-Fi tile', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  await expect(page.getByRole('main').getByRole('button', { name: 'History' })).toBeVisible()
  await expect(tile(page)).toHaveCount(0)
})

test('the Wi-Fi tile opens the QR code, the name and the password, live, and the Network tab has no Wi-Fi', async ({ testbed }) => {
  const page = await withWifi(testbed)
  await page.goto('/')
  const { spec } = (await testbed.get('/api/v1/wifi')).body as Wifi

  await tile(page).click()

  await expect(sheet(page).getByRole('heading', { name: spec.name })).toBeVisible()
  await expect(sheet(page).getByText(spec.password, { exact: true })).toBeVisible()
  // No hint, and no text button.
  await expect(sheet(page).getByText(/camera/i)).toHaveCount(0)
  await expect(sheet(page).getByRole('button', { name: 'Share' })).toHaveCount(0)

  // Characters the WIFI: format reserves are escaped in the code.
  await testbed.request('PATCH', '/api/v1/wifi', { spec: { name: 'Attic; Loft' } })
  await expect(sheet(page).getByRole('heading', { name: 'Attic; Loft' })).toBeVisible()
  const code = sheet(page).getByRole('img', { name: 'QR code to join Attic; Loft' })
  await expect(code.locator('path')).toHaveAttribute('d', qrCode(`WIFI:T:WPA;S:Attic\\; Loft;P:${spec.password};;`).path)

  await page.keyboard.press('Escape')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Network' }).click()
  await expect(page.getByRole('heading', { name: 'Network', level: 1 })).toBeVisible()
  await expect(page.getByRole('list', { name: 'Network' })).toBeVisible()
  await expect(page.getByRole('region', { name: 'Wi-Fi' })).toHaveCount(0)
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
