// A device moved to another access group, at phone width: alone on one of the box's ports, the
// core has the simulator drop that port's link at once, so the device asks for its new group's
// address; behind a switch (two devices on one port, an inferred switch) nothing drops, and the
// device follows at its next renewal.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const PRINTER = '02:00:00:00:00:03'

/** Every port the core had the simulator drop the link of, in order. */
async function bounced(testbed: Testbed) {
  return JSON.parse(await testbed.sim('show')).bounced as number[]
}

/** Opens the device named `name` from the Devices tab, and taps `group` on its sheet. */
async function moveTo(page: Page, name: string, group: string) {
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await page.getByRole('main').getByRole('button', { name: new RegExp(name) }).click()
  const sheet = page.getByRole('dialog', { name })
  const chooser = sheet.getByRole('radiogroup', { name: 'Access group' })
  await chooser.getByRole('radio', { name: group }).click()
  await expect(chooser.getByRole('radio', { name: group })).toBeChecked()
  await page.keyboard.press('Escape')
  await expect(sheet).toHaveCount(0)
}

test('a tablet alone on a port has its port bounced when moved, and a laptop behind a switch does not', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('lease', TABLET, '--hostname', 'tablet', '--port', '3')
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--port', '2')
  await testbed.sim('lease', PRINTER, '--hostname', 'printer', '--port', '2')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  await moveTo(page, 'tablet', 'Home')
  await expect.poll(() => bounced(testbed)).toEqual([3])

  await moveTo(page, 'laptop', 'Home')
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).dhcp.groups[0].devices).toContain(LAPTOP)
  expect(await bounced(testbed)).toEqual([3])
})
