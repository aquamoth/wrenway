// A device's default icon is its likely system's (#224), at phone width: from what its DHCP client
// sent (its vendor class, the options it asked for), from the name it gave, and from the browser
// someone signed in from on it, in its row, on its sheet and on the map; one it has no guess for
// keeps the plain device's, and an icon someone picked wins over the guess. Which system each thing
// tells is the core's unit tests' (crates/core/src/likely_os.rs), which the API tests check end to
// end (crates/core/tests/api/likely_os.rs); which icon each system gets is src/devices/icon.test.ts's.
import type { Locator, Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const LAPTOP = '02:00:00:00:00:01'
const PHONE = '02:00:00:00:00:02'
const DESKTOP = '02:00:00:00:00:03'
const NAMED = '02:00:00:00:00:04'
const TABLET = '02:00:00:00:00:05'

/** The icon drawn for `name` (such as `tabler:brand-windows`) inside `place`. */
const icon = (place: Locator, name: string) => place.locator(`svg[data-icon="${name}"]`)
/** The device named `name` in the Devices tab's list. */
const row = (page: Page, name: string) => page.getByRole('main').getByRole('button', { name: new RegExp(`^${name}\\b`) })
/** The device named `name` on the map. */
const onMap = (page: Page, name: string) => page.getByRole('list', { name: 'Network' }).getByRole('button', { name: new RegExp(`^${name} `) })

async function devicesTab(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await expect(page.getByRole('heading', { name: 'Devices', level: 1 })).toBeVisible()
  return page
}

test('each device shows its likely system’s icon by what its DHCP client sent or the name it gave, and the rest the plain device’s', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop', '--vendor-class', 'MSFT 5.0', '--port', '2')
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--asks-for', '1,121,3,6,15,119,252', '--port', '2')
  await testbed.sim('lease', DESKTOP, '--hostname', 'desktop', '--asks-for', '1,3,6,12,15,33,42,114,119,120,121', '--port', '3')
  await testbed.sim('lease', NAMED, '--hostname', 'android-1a2b3c4d5e6f7a8b', '--port', '3')
  await testbed.sim('lease', TABLET, '--hostname', 'tablet', '--port', '3')
  const page = await devicesTab(testbed)

  await expect(icon(row(page, 'laptop'), 'tabler:brand-windows')).toBeVisible()
  await expect(icon(row(page, 'phone'), 'tabler:brand-apple')).toBeVisible()
  await expect(icon(row(page, 'desktop'), 'tabler:terminal-2')).toBeVisible()
  await expect(icon(row(page, 'android-1a2b3c4d5e6f7a8b'), 'tabler:brand-android')).toBeVisible()
  await expect(icon(row(page, 'tablet'), 'tabler:devices')).toBeVisible()

  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Network' }).click()
  await expect(icon(onMap(page, 'laptop'), 'tabler:brand-windows')).toBeVisible()
  await expect(icon(onMap(page, 'desktop'), 'tabler:terminal-2')).toBeVisible()
})

test('a device someone signs in from shows its browser’s system, and an icon picked on its sheet wins until the default is given back', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const own = await testbed.phone({ device: TABLET })
  await own.goto('/')
  await expect(own.getByRole('heading', { name: 'Sign in' })).toBeVisible()

  // Its browser is a phone's Chrome on Android.
  await own.getByLabel('Admin password').fill(PASSWORD)
  await own.getByRole('button', { name: 'Sign in' }).click()
  await expect(own.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  const page = await devicesTab(testbed)
  await expect(icon(row(page, 'tablet'), 'tabler:brand-android')).toBeVisible()

  await row(page, 'tablet').click()
  const sheet = page.getByRole('dialog', { name: 'tablet' })
  await expect(icon(sheet.getByRole('button', { name: 'Change icon' }), 'tabler:brand-android')).toBeVisible()
  await sheet.getByRole('button', { name: 'Change icon' }).click()
  const picker = page.getByRole('dialog', { name: 'Choose an icon' })
  await picker.getByRole('region', { name: 'Likely' }).getByRole('button', { name: 'device-tablet', exact: true }).click()
  await expect(picker).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(icon(row(page, 'tablet'), 'tabler:device-tablet')).toBeVisible()

  await row(page, 'tablet').click()
  await sheet.getByRole('button', { name: 'Change icon' }).click()
  await picker.getByRole('button', { name: 'Use the default icon' }).click()
  await expect(picker).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(icon(row(page, 'tablet'), 'tabler:brand-android')).toBeVisible()
})
