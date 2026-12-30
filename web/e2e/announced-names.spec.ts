// A device nobody named takes the name it announces on the network, live, before the one it gave for its
// lease (#506), and one the owner named keeps the owner's. What is heard, and of whom, is the HAL's
// (crates/debian-hal/src/announced.rs and crates/behaviour/tests/behaviour/announced.rs).
import { expect, test } from './testbed'

const PRINTER = '02:00:00:00:00:01'
const TV = '02:00:00:00:00:02'

test('a device takes the name it announces, live, and one the owner named keeps the owner’s', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('lease', PRINTER, '--hostname', 'BRW0123456789AB', '--port', '2')
  await testbed.sim('lease', TV, '--hostname', 'tv-0a1b', '--port', '3')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  const row = (name: string) => page.getByRole('main').getByRole('button', { name: new RegExp(`^${name}\\b`) })
  await expect(row('BRW0123456789AB')).toBeVisible()

  await testbed.sim('announce', PRINTER, 'Kitchen printer')
  await expect(row('Kitchen printer')).toBeVisible()
  await expect(row('BRW0123456789AB')).toHaveCount(0)

  await row('tv-0a1b').click()
  const name = page.getByRole('dialog').getByRole('textbox', { name: 'Name' })
  await name.fill('Grandma’s TV')
  await name.press('Enter')
  await page.keyboard.press('Escape')
  await expect(row('Grandma’s TV')).toBeVisible()
  await testbed.sim('announce', TV, 'Smart TV')
  await testbed.sim('announce', PRINTER, 'Office printer')
  await expect(row('Office printer')).toBeVisible()
  await expect(row('Grandma’s TV')).toBeVisible()
})
