// Forgetting a device, a switch or an access point at phone width (#163): Forget in its sheet asks in
// a confirmation dialog over the sheet (#178), and then it is gone from every list, the map included,
// with its links; History lists it, and Roll back brings it back with its name and group. One online
// when it is forgotten comes back at once as a new one, in Untrusted, and Roll back to before the
// Forget brings it back as it was all the same (#165). Nobody forgets the device they are using.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'
const HALL_SWITCH = '02:00:00:00:00:21'

async function onTab(page: Page, tab: string, heading: string) {
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: tab }).click()
  await expect(page.getByRole('heading', { name: heading, level: 1 })).toBeVisible()
}

const row = (page: Page, name: RegExp) => page.getByRole('main').getByRole('button', { name })

/** The access group the simulator was last told `mac` is in, by its reachability area. */
async function groupOf(testbed: Testbed, mac: string) {
  const { reachability } = JSON.parse(await testbed.sim('show')) as { reachability?: { groups: { id: string; devices: string[] }[] } }
  return reachability?.groups.find((g) => g.devices.includes(mac))?.id
}

test('Forget in a device’s sheet asks in a dialog that Cancel and Esc leave as it was, then the device is gone everywhere, and Roll back brings it back with its name and group', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.sim('leave', TABLET)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await onTab(page, 'Devices', 'Devices')

  await row(page, /tablet/).click()
  const sheet = page.getByRole('dialog', { name: 'tablet' })
  await sheet.getByRole('button', { name: 'Forget this device' }).click()
  const ask = page.getByRole('alertdialog', { name: 'Forget tablet?' })
  await expect(ask).toHaveAccessibleDescription(
    'The router forgets its name, its access group and everything else set for it. If it is still connected, or connects again, it comes back as a new device in Untrusted. You can undo this in History.',
  )
  // Cancel leaves everything as it was, and so does Esc: the sheet stays open, its buttons where they were.
  await ask.getByRole('button', { name: 'Cancel' }).click()
  await expect(ask).toBeHidden()
  await sheet.getByRole('button', { name: 'Forget this device' }).click()
  await page.keyboard.press('Escape')
  await expect(ask).toBeHidden()
  await expect(sheet).toBeVisible()
  await expect(row(page, /tablet/)).toBeVisible()

  await sheet.getByRole('button', { name: 'Forget this device' }).click()
  await ask.getByRole('button', { name: 'Forget', exact: true }).click()

  await expect(ask).toBeHidden()
  await expect(sheet).toBeHidden()
  await expect(page.getByText('No devices yet.')).toBeVisible()
  await expect.poll(() => groupOf(testbed, TABLET)).toBeUndefined()

  await onTab(page, 'Home', 'Home')
  await page.getByRole('main').getByRole('button', { name: 'History' }).click()
  const rows = page.getByRole('dialog', { name: 'History' }).getByRole('listitem')
  await expect(rows.first()).toHaveText(/^Revision 3 Forgot device "tablet"/)
  await rows.nth(1).getByRole('button').click()
  await page.getByRole('dialog', { name: 'Revision 2' }).getByRole('button', { name: 'Roll back to revision 2' }).click()
  await expect(rows.first()).toHaveText(/^Revision 4 Rolled back to revision 2/)
  await page.keyboard.press('Escape')

  await onTab(page, 'Devices', 'Devices')
  await expect(row(page, /tablet/)).toContainText('Home')
  await expect.poll(() => groupOf(testbed, TABLET)).toBe('home')
})

test('a device online when it is forgotten comes back at once as a new one, in Untrusted, Roll back brings it back as it was, and the device in use can’t be forgotten', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.device(LAPTOP, 'laptop', 'home')
  const page = await testbed.phone({ signedIn: true, device: TABLET })
  await page.goto('/')
  await onTab(page, 'Devices', 'Devices')

  await row(page, /tablet/).click()
  const mine = page.getByRole('dialog', { name: 'tablet' })
  const forgetMine = mine.getByRole('button', { name: 'Forget this device' })
  await expect(forgetMine).toBeDisabled()
  await expect(forgetMine).toHaveAttribute('title', '"tablet" is the device you are using: forgetting it could cut you off, so you can\'t forget it.')
  await page.keyboard.press('Escape')
  await expect(mine).toBeHidden()

  await row(page, /laptop/).click()
  const sheet = page.getByRole('dialog', { name: 'laptop' })
  await sheet.getByRole('button', { name: 'Forget this device' }).click()
  await page.getByRole('alertdialog', { name: 'Forget laptop?' }).getByRole('button', { name: 'Forget', exact: true }).click()

  await expect(sheet).toBeHidden()
  await expect(row(page, /laptop/)).toContainText('Untrusted')
  await expect.poll(() => groupOf(testbed, LAPTOP)).toBe('untrusted')

  // Roll back to before the Forget, and it is the laptop in Home again, once (#165).
  await onTab(page, 'Home', 'Home')
  await page.getByRole('main').getByRole('button', { name: 'History' }).click()
  const rows = page.getByRole('dialog', { name: 'History' }).getByRole('listitem')
  await expect(rows.first()).toHaveText(/Forgot device "laptop"/)
  await rows.nth(1).getByRole('button').click()
  await page.getByRole('dialog', { name: /^Revision \d+$/ }).getByRole('button', { name: /^Roll back to revision \d+$/ }).click()
  await expect(rows.first()).toHaveText(/Rolled back to revision/)
  await page.keyboard.press('Escape')
  await onTab(page, 'Devices', 'Devices')
  await expect(row(page, /laptop/)).toHaveCount(1)
  await expect(row(page, /laptop/)).toContainText('Home')
  await expect.poll(() => groupOf(testbed, LAPTOP)).toBe('home')
})

test('Forget in a switch’s sheet asks in a dialog over its Open settings and Check settings, then takes it off the map with its links', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.activate()
  // Trusted by cable from the moment it is found (#203).
  const hall = await testbed.found('hall-switch')
  await testbed.setUpByHand(hall.id)
  expect((await testbed.request('POST', `/api/v1/infrastructure/${hall.id}/check`)).status).toBe(200)
  // Unplugged for good, so it isn't heard again.
  await testbed.sim('leave', HALL_SWITCH)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  const map = page.getByRole('list', { name: 'Network' })
  const hallSwitch = map.getByRole('button', { name: 'hall-switch', exact: true })
  await expect(hallSwitch).toBeVisible()

  // A tap selects it, and a tap on the selected hub opens its sheet.
  await hallSwitch.click()
  await expect(hallSwitch).toHaveAttribute('aria-current', 'true')
  await hallSwitch.click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await sheet.getByRole('button', { name: 'Forget this switch' }).click()
  const ask = page.getByRole('alertdialog', { name: 'Forget hall-switch?' })
  await expect(ask).toHaveAccessibleDescription(
    'The router forgets its name, its trust and everything else set for it. If it is still connected, or connects again, it comes back as a new, untrusted switch. You can undo this in History.',
  )
  // The dialog is over the sheet, which keeps its buttons: Open settings and Check settings stay where they were.
  await expect(sheet.getByRole('link', { name: 'Open settings' })).toBeVisible()
  await expect(sheet.getByRole('button', { name: /^Settings OK/ })).toBeVisible()
  await ask.getByRole('button', { name: 'Cancel' }).click()
  await expect(ask).toBeHidden()
  await expect(hallSwitch).toBeVisible()

  await sheet.getByRole('button', { name: 'Forget this switch' }).click()
  await ask.getByRole('button', { name: 'Forget', exact: true }).click()

  await expect(ask).toBeHidden()
  await expect(sheet).toBeHidden()
  await expect(hallSwitch).toHaveCount(0)
  const links = (await testbed.get('/api/v1/links')).body as { items: { status: { ends: { item: string }[] } }[] }
  expect(links.items.filter((link) => link.status.ends.some((end) => end.item === hall.id))).toEqual([])
})
