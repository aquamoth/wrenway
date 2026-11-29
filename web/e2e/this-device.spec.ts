// Which device a page is on. The core tells by the source address of the request alone, as on a real
// appliance; under the hardware simulator, each browser reaches it through the port `wrenway-sim
// browse` opened for its device, from that device's address. So two browsers on one computer are two
// devices, and each one's device list marks its own.
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

/** The names of the devices the Devices tab marks as this device. */
async function marked(page: Page) {
  await page.goto('/#devices')
  const rows = page.getByRole('button').filter({ hasText: /tablet|laptop/ })
  await expect(rows).toHaveCount(2)
  const names = await rows.filter({ hasText: 'this device' }).allInnerTexts()
  return names.map((text) => text.match(/tablet|laptop/)?.[0])
}

test('two browsers on one computer are two devices, and each one marks its own in the device list', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.device(LAPTOP, 'laptop', 'home')

  const onTheTablet = await testbed.phone({ signedIn: true, device: TABLET })
  const onTheLaptop = await testbed.phone({ signedIn: true, device: LAPTOP })
  const elsewhere = await testbed.phone({ signedIn: true })

  expect(await marked(onTheTablet)).toEqual(['tablet'])
  expect(await marked(onTheLaptop)).toEqual(['laptop'])
  // From 127.0.0.1, no device's address: the core can't tell which device this browser is on.
  expect(await marked(elsewhere)).toEqual([])
})

test('in first boot, the Devices step marks the device each browser is on', async ({ testbed }) => {
  await testbed.start()
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'devices' } })
  await testbed.device(TABLET, 'tablet')
  await testbed.device(LAPTOP, 'laptop')
  const onTheTablet = await testbed.phone({ signedIn: true, device: TABLET })
  await onTheTablet.goto('/')
  await expect(onTheTablet.getByRole('heading', { name: 'Your devices' })).toBeVisible()

  await expect(onTheTablet.getByRole('button', { name: /tablet/ })).toContainText('this device')
  await expect(onTheTablet.getByRole('button', { name: /laptop/ })).not.toContainText('this device')
})
