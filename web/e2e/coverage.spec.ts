// The Wi-Fi's coverage on the floor plans (#421), on a phone that is on an access point's Wi-Fi: the owner
// taps Measure, taps the plan where they stand, waits until it says so, and has a heatmap of each access
// point the phone heard. What a signal at a place is, and the colours between, are the unit tests'
// (src/pages/network/coverage.test.ts); what counts as measured the core's (crates/core/src/measuring.rs).
import type { Page } from '@playwright/test'
import { png } from './png'
import { expect, test } from './testbed'

const PHONE = '02:00:00:00:00:01'
const ROUTER = '02:00:00:00:00:42'
const ATTIC_AP = '02:00:00:00:00:23'
const MEASURED = { timeout: 20_000 }

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const heats = (page: Page, n: number) => expect(page.locator('canvas')).toHaveAttribute('data-heat', String(n))

test('a phone measures the Wi-Fi place by place, and each access point it heard has a heatmap', async ({ testbed }) => {
  test.setTimeout(120_000)
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('openwrt', ROUTER, '--port', '2', '--wifi-router')
  await testbed.sim('snmp', 'access-point', '127.0.3.11', ATTIC_AP, '--name', 'attic-ap', '--model', 'Example AP-2', '--port', '3')
  await testbed.activate()
  await testbed.trust('attic-ap')
  const id = await testbed.trust('Router 00:42')
  await expect.poll(async () => (await testbed.request('POST', `/api/v1/infrastructure/${id}/adopt`, {})).status, MEASURED).toBe(202)
  await testbed.device(PHONE, 'phone', 'home')

  const page = await testbed.phone({ signedIn: true, device: PHONE })
  await page.goto('/#network')
  await expect(button(page, 'Arrange')).toBeVisible()
  await expect(button(page, 'Wi-Fi coverage')).toHaveCount(0)
  await button(page, 'Arrange').click()
  await page.getByLabel('Add floor plan').setInputFiles({ name: 'ground.png', mimeType: 'image/png', buffer: png(800, 600, () => [235, 235, 235]) })
  await expect(page.getByRole('button', { name: 'Floor plan 1' })).toBeVisible()
  await button(page, 'Done').click()

  await button(page, 'Wi-Fi coverage').click()
  await expect(page.getByRole('heading', { name: 'Coverage' })).toBeVisible()
  await heats(page, 0)
  await button(page, 'Measure').click()
  const card = page.getByRole('region', { name: 'Coverage' })
  const says = card.getByRole('status')
  await expect(says).toHaveText(/^Join .+ near Router 00:42\.$/, { timeout: 60_000 })

  // On its Wi-Fi, it hears both of the router's bands. The other access point has none that is known.
  await testbed.sim('lease', PHONE, '--on', ROUTER, '--signal', '-52')
  await testbed.sim('hears', PHONE, `${ROUTER}/5=-48`, `${ROUTER}/2.4=-41`)
  await expect(says).toHaveText('Tap where you stand.', MEASURED)
  const canvas = (await page.locator('canvas').boundingBox())!
  const middle = { x: canvas.x + canvas.width / 2, y: canvas.y + canvas.height / 2 - 95 }
  await page.mouse.click(middle.x - 70, middle.y)
  await expect(says).toHaveText('Hold still.')
  await expect(says).toHaveText('Done. Tap the next place.', MEASURED)
  const row = (name: string) => card.getByRole('listitem').filter({ hasText: name })
  await expect(row('Router 00:42')).toContainText('5 GHz · −48 dBm')
  await expect(row('attic-ap')).toContainText('Not measured')
  await heats(page, 1)

  // One that tells nothing any more is only heard by the access point, which is marked.
  await testbed.sim('hears', PHONE)
  await page.mouse.click(middle.x + 70, middle.y)
  await expect(says).toHaveText('Hold still.')
  await button(page, 'Done').click()
  await expect(page.getByRole('button', { name: 'Place 1: −48 dBm' })).toBeVisible()

  // Each access point has its own, and one that wasn't measured has none.
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name: 'attic-ap' }).click()
  await expect(card.getByRole('button', { name: 'attic-ap' })).toHaveAttribute('aria-pressed', 'true')
  await heats(page, 0)
  await expect(page.getByRole('button', { name: 'Place 1: not measured' })).toBeVisible()
  await button(page, 'Best').click()
  await heats(page, 1)
  await button(page, '2.4 GHz').click()
  const place = page.getByRole('button', { name: 'Place 1: −41 dBm' })
  await place.click()
  const sheet = page.getByRole('dialog', { name: 'Measured place' })
  await expect(sheet.getByRole('listitem').filter({ hasText: 'attic-ap' })).toContainText('Not measured')
  await sheet.getByRole('button', { name: 'Remove', exact: true }).click()
  await expect(place).toHaveCount(0)
})
