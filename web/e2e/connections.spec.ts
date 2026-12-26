// Which access group may connect to which (#454), at phone width: the grid opened from the Family tab, a
// column for each group that connects and a row for what it may connect to, and the same column on each
// group's own sheet.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

async function onFamily(testbed: Testbed, device?: string): Promise<Page> {
  const page = await testbed.phone({ signedIn: true, device })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  return page
}

const grid = (page: Page) => page.getByRole('dialog', { name: 'Connections' })
const cell = (page: Page, from: string, to: string) => grid(page).getByRole('group', { name: `${from} may connect to` }).getByRole('checkbox', { name: to, exact: true })
/** What each group may connect to at the HAL, by its id. */
const reaches = async (testbed: Testbed, id: string) =>
  JSON.parse(await testbed.sim('show')).reachability.groups.find((group: { id: string }) => group.id === id)

test('the grid starts with Home let in everywhere, and each cell lets one group connect to one other, one way', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.request('POST', '/api/v1/groups', { spec: { name: 'Things' } })
  const page = await onFamily(testbed)
  await page.getByRole('button', { name: 'Connections' }).click()

  const columns = ['Home', 'Things', 'Visitors', 'Untrusted']
  const rows = [...columns, 'Internet', 'Router']
  await expect(grid(page).getByRole('group')).toHaveCount(4)
  const checked = async () => {
    const on: string[] = []
    for (const from of columns) for (const to of rows) if (await cell(page, from, to).isChecked()) on.push(`${from} ${to}`)
    return on
  }
  const start = [...rows.map((to) => `Home ${to}`), 'Things Things', 'Things Internet', 'Visitors Visitors', 'Visitors Internet', 'Untrusted Untrusted', 'Untrusted Internet']
  expect(await checked()).toEqual(start)
  for (const group of columns) await expect(cell(page, group, group), 'its own is nobody’s to change').toBeDisabled()
  await expect(cell(page, 'Home', 'Router'), 'the last group that reaches the router keeps it').toBeDisabled()
  await expect(cell(page, 'Home', 'Router')).toHaveAttribute('title', 'One access group has to reach the router.')
  await expect(grid(page).getByText('Black hole')).toHaveCount(0)
  for (const icon of ['world', 'router']) await expect(grid(page).locator(`[data-icon="tabler:${icon}"] path`).first()).toBeAttached()

  // Quick taps in one column all count.
  await cell(page, 'Visitors', 'Things').click()
  await cell(page, 'Visitors', 'Untrusted').click()
  await cell(page, 'Things', 'Internet').click()
  await cell(page, 'Home', 'Untrusted').click()

  await expect.poll(async () => (await reaches(testbed, 'visitors')).reaches).toEqual(['1', 'untrusted'])
  await expect.poll(async () => (await reaches(testbed, '1')).internet).toBe(false)
  await expect.poll(async () => (await reaches(testbed, 'home')).reaches).toEqual(['home', '1', 'visitors', 'infrastructure'])
  expect((await reaches(testbed, '1')).reaches, 'and not the other way').toEqual(['1'])
  await page.keyboard.press('Escape')
  await expect(page.getByRole('main').getByRole('button', { name: /^Things/ }).locator('../..')).toContainText('No internet')
})

test('a group’s own sheet has its column of the grid, and the two show the same', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.request('POST', '/api/v1/groups', { spec: { name: 'Things' } })
  const page = await onFamily(testbed)

  await page.getByRole('main').getByRole('button', { name: /^Visitors/ }).click()
  const own = page.getByRole('dialog', { name: 'Visitors' }).getByRole('group', { name: 'Visitors may connect to' })
  await expect(own.getByRole('checkbox')).toHaveCount(6)
  await own.getByRole('checkbox', { name: 'Things' }).click()
  await expect.poll(async () => (await reaches(testbed, 'visitors')).reaches).toEqual(['1'])
  await page.keyboard.press('Escape')

  await page.getByRole('button', { name: 'Connections' }).click()
  await expect(cell(page, 'Visitors', 'Things')).toBeChecked()
  await expect(cell(page, 'Things', 'Visitors')).not.toBeChecked()
})

test('on a phone many groups scroll sideways under the row names, which stay put', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  for (const name of ['Things', 'Office', 'Kids', 'Garden']) await testbed.request('POST', '/api/v1/groups', { spec: { name } })
  const page = await onFamily(testbed)
  await page.getByRole('button', { name: 'Connections' }).click()
  const name = grid(page).getByText('Internet', { exact: true })
  const last = cell(page, 'Untrusted', 'Internet')
  await expect(last).not.toBeInViewport()
  const before = (await name.boundingBox())!.x

  await last.scrollIntoViewIfNeeded()

  await expect(last).toBeInViewport({ ratio: 1 })
  expect((await name.boundingBox())!.x).toBe(before)
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), 'the page itself never does').toBe(true)
})

test('a change to who reaches the router is confirmed once the page reaches it again', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await onFamily(testbed, TABLET)
  await page.getByRole('button', { name: 'Connections' }).click()

  await cell(page, 'Visitors', 'Router').click()

  await expect.poll(async () => (await testbed.get('/api/v1/groups/visitors')).body).toMatchObject({ spec: { management: true } })
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  await expect(cell(page, 'Home', 'Router'), 'no longer the last').toBeEnabled()
  await cell(page, 'Visitors', 'Router').click()
  await expect(cell(page, 'Home', 'Router')).toBeDisabled()
})
