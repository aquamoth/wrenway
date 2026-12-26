// How fast each device of an access group may download from the internet (#472) and upload to it (#454), at
// phone width: a field for each on the group's own sheet, empty while that isn't limited.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const CAMERA = '02:00:00:00:00:01'

async function openGroup(page: Page, name: string) {
  await page.getByRole('main').getByRole('button', { name: new RegExp(`^${name}`) }).click()
  return page.getByRole('dialog', { name })
}

type Limit = 'Download limit' | 'Upload limit'
const field = (page: Page, limit: Limit) => page.getByRole('textbox', { name: limit })
/** What the HAL holds the group's devices to. */
const held = async (testbed: Testbed, id: string) =>
  JSON.parse(await testbed.sim('show')).rate_limits.groups.find((group: { id: string }) => group.id === id)

for (const { limit, kbps, other, refused } of [
  { limit: 'Download limit', kbps: 'download_kbps', other: 'upload_kbps', refused: 'A download limit is from 0.1 to 10000 Mbit/s.' },
  { limit: 'Upload limit', kbps: 'upload_kbps', other: 'download_kbps', refused: 'An upload limit is from 0.1 to 10000 Mbit/s.' },
] as const) test(`the owner sets a group’s ${limit.toLowerCase()}, changes it and removes it`, async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.request('POST', '/api/v1/groups', { spec: { name: 'Things' } })
  await testbed.device(CAMERA, 'camera', '1')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await openGroup(page, 'Things')
  await expect(field(page, limit)).toHaveValue('')
  await expect(field(page, limit)).toHaveAttribute('placeholder', 'None')

  await field(page, limit).fill('5')
  await field(page, limit).press('Enter')
  await expect.poll(() => held(testbed, '1')).toEqual({ id: '1', devices: [CAMERA], [other]: null, [kbps]: 5000 })

  // A decimal comma is one too.
  await field(page, limit).fill('1,5')
  await field(page, limit).press('Enter')
  await expect.poll(async () => (await held(testbed, '1'))[kbps]).toBe(1500)
  await expect(field(page, limit)).toHaveValue('1.5')

  for (const wrong of ['fast', '0']) {
    await field(page, limit).fill(wrong)
    await field(page, limit).press('Enter')
    await expect(page.getByText(refused)).toBeVisible()
    await expect(field(page, limit)).toHaveAttribute('aria-invalid', 'true')
  }
  expect((await held(testbed, '1'))[kbps], 'neither is one').toBe(1500)

  await field(page, limit).fill('')
  await field(page, limit).press('Enter')
  await expect.poll(() => held(testbed, '1')).toBeUndefined()
  await expect(field(page, limit)).toHaveValue('')
})

test('Untrusted, which has a limit of its own, has a field for neither', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()

  const sheet = await openGroup(page, 'Untrusted')

  await expect(sheet.getByRole('group', { name: 'Untrusted may connect to' })).toBeVisible()
  await expect(field(page, 'Download limit')).toHaveCount(0)
  await expect(field(page, 'Upload limit')).toHaveCount(0)
})
