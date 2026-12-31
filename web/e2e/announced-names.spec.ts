// A device nobody named takes the name it announces on the network, live, before the one it gave for its
// lease (#506), and one the owner named keeps the owner's. Its default icon is what it announces it is,
// before its likely system's, and one picked for it stays. What is heard, and of whom, is the HAL's
// (crates/debian-hal/src/announced.rs and crates/behaviour/tests/behaviour/announced.rs).
import { expect, test } from './testbed'

const PRINTER = '02:00:00:00:00:01'
const TV = '02:00:00:00:00:02'

test('a device takes the name it announces and the icon of what it is, live, and what the owner set stays', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('lease', PRINTER, '--hostname', 'BRW0123456789AB', '--port', '2')
  await testbed.sim('lease', TV, '--hostname', 'tv-0a1b', '--vendor-class', 'android-dhcp-14', '--port', '3')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  const row = (name: string) => page.getByRole('main').getByRole('button', { name: new RegExp(`^${name}\\b`) })
  const icon = (name: string, drawn: string) => row(name).locator(`svg[data-icon="tabler:${drawn}"]`)
  await expect(icon('BRW0123456789AB', 'devices')).toBeVisible()

  await testbed.sim('announce', PRINTER, 'Kitchen printer', '--kind', 'printer')
  await expect(icon('Kitchen printer', 'printer')).toBeVisible()
  await expect(row('BRW0123456789AB')).toHaveCount(0)

  await row('tv-0a1b').click()
  const name = page.getByRole('dialog').getByRole('textbox', { name: 'Name' })
  await name.fill('Grandma’s TV')
  await name.press('Enter')
  await page.keyboard.press('Escape')
  await expect(row('Grandma’s TV')).toBeVisible()
  await expect(icon('Grandma’s TV', 'brand-android')).toBeVisible()
  await testbed.sim('announce', TV, 'Smart TV', '--kind', 'tv')
  await testbed.sim('announce', PRINTER, 'Office printer')
  await expect(row('Office printer')).toBeVisible()
  await expect(icon('Grandma’s TV', 'device-tv')).toBeVisible()

  await row('Grandma’s TV').click()
  await page.getByRole('dialog', { name: 'Grandma’s TV' }).getByRole('button', { name: 'Change icon' }).click()
  const picker = page.getByRole('dialog', { name: 'Choose an icon' })
  await picker.getByRole('region', { name: 'Likely' }).getByRole('button', { name: 'lamp', exact: true }).click()
  await expect(picker).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(icon('Grandma’s TV', 'lamp')).toBeVisible()
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Network' }).click()
  const map = page.getByRole('list', { name: 'Network' })
  await expect(map.getByRole('button', { name: /^Office printer / }).locator('svg[data-icon="tabler:printer"]')).toBeVisible()
})
