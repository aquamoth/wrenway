// How fast each device of an access group may upload to the internet (#454), at phone width: a field on the
// group's own sheet, empty while that isn't limited.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const CAMERA = '02:00:00:00:00:01'

async function openGroup(page: Page, name: string) {
  await page.getByRole('main').getByRole('button', { name: new RegExp(`^${name}`) }).click()
  return page.getByRole('dialog', { name })
}

const field = (page: Page) => page.getByRole('textbox', { name: 'Upload limit' })
/** What the HAL holds the group's devices to. */
const held = async (testbed: Testbed, id: string) =>
  JSON.parse(await testbed.sim('show')).rate_limits.groups.find((group: { id: string }) => group.id === id)

test('the owner limits a group’s uploads, changes the limit and removes it', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.request('POST', '/api/v1/groups', { spec: { name: 'Things' } })
  await testbed.device(CAMERA, 'camera', '1')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await openGroup(page, 'Things')
  await expect(field(page)).toHaveValue('')
  await expect(field(page)).toHaveAttribute('placeholder', 'None')

  await field(page).fill('5')
  await field(page).press('Enter')
  await expect.poll(() => held(testbed, '1')).toEqual({ id: '1', devices: [CAMERA], download_kbps: null, upload_kbps: 5000 })

  // A decimal comma is one too.
  await field(page).fill('1,5')
  await field(page).press('Enter')
  await expect.poll(async () => (await held(testbed, '1')).upload_kbps).toBe(1500)
  await expect(field(page)).toHaveValue('1.5')

  for (const wrong of ['fast', '0']) {
    await field(page).fill(wrong)
    await field(page).press('Enter')
    await expect(page.getByText('An upload limit is from 0.1 to 10000 Mbit/s.')).toBeVisible()
    await expect(field(page)).toHaveAttribute('aria-invalid', 'true')
  }
  expect((await held(testbed, '1')).upload_kbps, 'neither is one').toBe(1500)

  await field(page).fill('')
  await field(page).press('Enter')
  await expect.poll(() => held(testbed, '1')).toBeUndefined()
  await expect(field(page)).toHaveValue('')
})

test('Untrusted, which has a limit of its own, has no field for one', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()

  const sheet = await openGroup(page, 'Untrusted')

  await expect(sheet.getByRole('group', { name: 'Untrusted may connect to' })).toBeVisible()
  await expect(field(page)).toHaveCount(0)
})
