// Forgetting a device, a switch or an access point at phone width (#163): Forget in its sheet asks
// again in place, and then it is gone from every list, the scheme included, with its links; History
// lists it, and Roll back brings it back with its name and group. One online when it is forgotten
// comes back at once as a new one, in Untrusted, and Roll back to before the Forget brings it back as
// it was all the same (#165). Nobody forgets the device they are using.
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

test('Forget in a device’s sheet asks again, then the device is gone everywhere, and Roll back brings it back with its name and group', async ({ testbed }) => {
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
  await sheet.getByRole('button', { name: 'Keep it' }).click()
  await sheet.getByRole('button', { name: 'Forget this device' }).click()
  await sheet.getByRole('button', { name: 'Forget tablet' }).click()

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
  await sheet.getByRole('button', { name: 'Forget laptop' }).click()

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

test('Forget in a switch’s sheet takes it off the scheme with its links', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('snmp', 'switch', '127.0.3.10', HALL_SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.activate()
  const { body: job } = await testbed.request('POST', '/api/v1/infrastructure/scan')
  const jobPath = `/api/v1/jobs/${(job as { id: string }).id}`
  await expect.poll(async () => ((await testbed.get(jobPath)).body as { status: { state: string } }).status.state).not.toBe('running')
  const items = ((await testbed.get('/api/v1/infrastructure')).body as { items: { id: string; spec: { name: string } }[] }).items
  const hall = items.find((i) => i.spec.name === 'hall-switch')!
  expect((await testbed.request('POST', `/api/v1/infrastructure/${hall.id}/check`)).status).toBe(200)
  expect((await testbed.request('PATCH', `/api/v1/infrastructure/${hall.id}`, { spec: { trusted: true } })).status).toBe(200)
  // Unplugged for good, so it isn't heard again.
  await testbed.sim('leave', HALL_SWITCH)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  const scheme = page.getByRole('list', { name: 'Network' })
  const hallSwitch = scheme.getByRole('button', { name: 'hall-switch', exact: true })
  await expect(hallSwitch).toBeVisible()

  // A tap moves the scheme to it, and a tap on the item in focus opens its sheet.
  await hallSwitch.click()
  await expect(page.getByRole('navigation', { name: 'Path' })).toHaveText('Router›hall-switch')
  await hallSwitch.click()
  const sheet = page.getByRole('dialog', { name: 'hall-switch' })
  await sheet.getByRole('button', { name: 'Forget this switch' }).click()
  await sheet.getByRole('button', { name: 'Forget hall-switch' }).click()

  await expect(sheet).toBeHidden()
  await expect(hallSwitch).toHaveCount(0)
  const links = (await testbed.get('/api/v1/links')).body as { items: { status: { ends: { item: string }[] } }[] }
  expect(links.items.filter((link) => link.status.ends.some((end) => end.item === hall.id))).toEqual([])
})
