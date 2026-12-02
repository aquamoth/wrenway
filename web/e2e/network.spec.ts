// The Network tab of the daily view at phone width: the internet, the router and every trusted switch
// and access point, each with a dot that says whether it is reachable, live; and the household's
// Wi-Fi, its name and password with a QR code to join it, to share with a visitor. In this build
// switches and access points show only as reachable: no speed test, no links. The Router's row shows
// the Settings tab, tested in settings.spec.ts.
import type { Page } from '@playwright/test'
import { qrCode } from '../src/pages/network/wifiCode'
import { expect, test, type Testbed } from './testbed'

const rows = (page: Page) => page.getByRole('list', { name: 'Network' }).getByRole('listitem')
const row = (page: Page, name: string) => rows(page).filter({ hasText: name })
const reachable = (page: Page, name: string) => row(page, name).getByRole('img', { name: 'Reachable' })
const unreachable = (page: Page, name: string) => row(page, name).getByRole('img', { name: 'Not reachable' })
const wifiSection = (page: Page) => page.getByRole('region', { name: 'Wi-Fi' })

type Item = { id: string; spec: { name: string } }

/**
 * Has the core scan the network and find whatever answers, then checks and trusts each one named in
 * `trust`, as its sheet does, and moves each named in `blackHole` to the Black hole. Needs a session.
 */
async function scanAndTrust(testbed: Testbed, trust: string[], blackHole: string[] = []) {
  const { body: job } = await testbed.request('POST', '/api/v1/infrastructure/scan')
  const path = `/api/v1/jobs/${(job as { id: string }).id}`
  await expect.poll(async () => ((await testbed.get(path)).body as { status: { state: string } }).status.state).not.toBe('running')
  const items = ((await testbed.get('/api/v1/infrastructure')).body as { items: Item[] }).items
  for (const name of [...trust, ...blackHole]) {
    const item = items.find((i) => i.spec.name === name)!
    expect((await testbed.request('POST', `/api/v1/infrastructure/${item.id}/check`)).status).toBe(200)
    const spec = trust.includes(name) ? { trusted: true } : { trusted: true, group: 'black_hole' }
    expect((await testbed.request('PATCH', `/api/v1/infrastructure/${item.id}`, { spec })).status).toBe(200)
  }
}

/** A signed-in phone on the Network tab of an activated appliance. */
async function networkTab(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await expect(page.getByRole('heading', { name: 'Network', level: 1 })).toBeVisible()
  return page
}

test('the tab lists the internet, the router and each trusted switch and access point, and one leaving and coming back shows live', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  await testbed.answering('access-point', '127.0.3.11', '02:00:00:00:00:22', 'attic-ap', 'Example AP-2')
  await testbed.answering('switch', '127.0.3.12', '02:00:00:00:00:23', 'desk-switch', 'Example GS-5')
  await testbed.answering('switch', '127.0.3.13', '02:00:00:00:00:24', 'old-switch', 'Example GS-4')
  await testbed.activate()
  // The desk switch is found but never trusted; the old one is trusted but in the Black hole.
  await scanAndTrust(testbed, ['hall-switch', 'attic-ap'], ['old-switch'])
  const page = await networkTab(testbed)

  // The internet and the router first, then the switches and access points in the order the scan found
  // them, which for two found by one scan is whichever answered first.
  await expect(rows(page)).toHaveCount(4)
  await expect(rows(page).nth(0)).toHaveText(/Internet/)
  await expect(rows(page).nth(1)).toHaveText(/Router/)
  for (const name of ['Internet', 'Router', 'hall-switch', 'attic-ap']) await expect(reachable(page, name)).toBeVisible()
  // Only the Router's row opens something (the Settings tab: settings.spec.ts), and nothing is
  // tested: no chevron on the others, no speed, no links.
  await expect(rows(page).getByRole('button')).toHaveCount(1)
  await expect(row(page, 'Router').getByRole('button')).toBeVisible()
  await expect(page.getByText(/Mbps|speed|link/i)).toHaveCount(0)

  await testbed.sim('leave', '02:00:00:00:00:21')
  await expect(unreachable(page, 'hall-switch')).toBeVisible()
  await expect(reachable(page, 'attic-ap')).toBeVisible()

  await testbed.answering('switch', '127.0.3.10', '02:00:00:00:00:21', 'hall-switch', 'Example GS-8')
  await expect(reachable(page, 'hall-switch')).toBeVisible()
})

test('the internet row follows the internet going down and coming back up', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await testbed.activate()
  const page = await networkTab(testbed)
  await expect(reachable(page, 'Internet')).toBeVisible()

  await testbed.sim('internet', '2', 'down')
  await expect(unreachable(page, 'Internet')).toBeVisible()

  await testbed.sim('internet', '2', 'up')
  await expect(reachable(page, 'Internet')).toBeVisible()
})

test('the router row is reachable while the page reaches the appliance, and nothing else is known meanwhile', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '2', '--internet')
  await testbed.activate()
  const page = await networkTab(testbed)
  await expect(reachable(page, 'Router')).toBeVisible()

  await testbed.stopCore()
  await expect(unreachable(page, 'Router')).toBeVisible()
  await expect(row(page, 'Internet').getByRole('img', { name: 'Unknown' })).toBeVisible()

  await testbed.startCore()
  await expect(reachable(page, 'Router')).toBeVisible()
  await expect(reachable(page, 'Internet')).toBeVisible()
})

test('the Router row shows the Settings tab', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await networkTab(testbed)

  await row(page, 'Router').getByRole('button').click()
  await expect(page.getByRole('heading', { name: 'Settings', level: 1 })).toBeVisible()
  await expect(page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Settings' })).toHaveAttribute('aria-current', 'page')
  await expect(page).toHaveURL(/#settings$/)
})

test('with no Wi-Fi there is no Wi-Fi section', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await networkTab(testbed)

  await expect(row(page, 'Router')).toBeVisible()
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
