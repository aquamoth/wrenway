// The family filter (#383): a parent installs it, chooses the children's group, and the names on its lists
// are refused to that group's devices alone, at once and after a restart without the internet. The group's
// sheet says so in one line. The plugin is the real one, its lists made up (`wrenway-sim name-lists`).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const NAME = 'Family filter (HaGeZi)'
const TABLET = '02:00:00:00:00:61'
const LAPTOP = '02:00:00:00:00:62'
const ADULT = 'adult.example.com'

const sheet = (page: Page) => page.getByRole('dialog', { name: NAME })
const value = (page: Page, label: string) => sheet(page).getByRole('region', { name: 'Details' }).locator('div', { has: page.getByText(label, { exact: true }) }).getByRole('definition')
const group = (page: Page) => page.getByRole('dialog', { name: 'Kids' })
const tab = (page: Page, name: string) => page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name })

async function screenshot(page: Page, name: string) {
  // Past the sheet's slide.
  await page.waitForTimeout(400)
  await page.screenshot({ path: test.info().outputPath(`${name}.png`), animations: 'disabled' })
}

/** What the resolver answers the device `hardwareAddress` for `name`. */
async function answered(testbed: Testbed, hardwareAddress: string, name = ADULT) {
  const { refused, instead } = JSON.parse(await testbed.sim('look-up', hardwareAddress, name)) as { refused: boolean; instead: string | null }
  return refused ? 'refused' : (instead ?? 'as ever')
}

/** A tablet in the group Kids and a laptop in Home, the filter on offer, and a signed-in phone on its sheet. */
async function onOffer(testbed: Testbed): Promise<Page> {
  await testbed.start()
  await testbed.sim('plugin-list', 'family-filter')
  await testbed.activate()
  const { body: kids } = await testbed.request('POST', '/api/v1/groups', { spec: { name: 'Kids' } })
  await testbed.device(TABLET, 'tablet', (kids as { id: string }).id)
  await testbed.device(LAPTOP, 'laptop', 'home')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#settings')
  await page.getByRole('main').getByRole('button', { name: 'Plugins' }).click()
  await page.getByRole('dialog', { name: 'Plugins' }).getByRole('button', { name: NAME }).click()
  return page
}

async function openKids(page: Page) {
  while (await page.getByRole('dialog').count()) {
    await page.keyboard.press('Escape')
    await page.waitForTimeout(400)
  }
  await tab(page, 'Family').click()
  await page.getByRole('main').getByRole('button', { name: /^Kids/ }).first().click()
}

test('a parent keeps adult sites from the children’s group alone, and it holds after a restart without the internet', async ({ testbed }) => {
  const page = await onOffer(testbed)
  await sheet(page).getByRole('button', { name: 'Install' }).click()
  await expect(value(page, 'State')).toHaveText('Choose the access groups')
  expect(await answered(testbed, TABLET), 'no group is chosen').toBe('as ever')

  await sheet(page).getByRole('button', { name: 'Kids' }).click()

  await expect(value(page, 'State')).toHaveText('On for Kids')
  await expect(value(page, 'List')).toHaveText(/^3 sites, /)
  await screenshot(page, 'plugin')
  await expect.poll(() => answered(testbed, TABLET)).toBe('refused')
  expect(await answered(testbed, TABLET, 'www.google.com')).toBe('forcesafesearch.google.com')
  expect(await answered(testbed, TABLET, 'example.com')).toBe('as ever')
  expect(await answered(testbed, LAPTOP)).toBe('as ever')

  // The group's sheet says so, and leads there.
  await openKids(page)
  await screenshot(page, 'group')
  await group(page).getByRole('button', { name: NAME }).click()
  await expect(value(page, 'State')).toHaveText('On for Kids')

  // The box and the core start again, and nothing on the internet answers.
  await testbed.restartSimulator()
  await testbed.sim('name-lists', '--unreachable')
  await testbed.sim('plugin-list', 'unreachable')
  await testbed.restartCore()
  await testbed.sim('lease', TABLET, '--hostname', 'tablet')
  await testbed.sim('lease', LAPTOP, '--hostname', 'laptop')
  await expect.poll(() => answered(testbed, TABLET)).toBe('refused')
  expect(await answered(testbed, LAPTOP)).toBe('as ever')
})

test('a list that can’t be fetched is told on both sheets, and comes by itself', async ({ testbed }) => {
  const page = await onOffer(testbed)
  await testbed.sim('name-lists', '--unreachable')
  await sheet(page).getByRole('button', { name: 'Install' }).click()
  await sheet(page).getByRole('button', { name: 'Kids' }).click()

  await expect(value(page, 'State')).toHaveText("The list couldn't be fetched")
  await openKids(page)
  await expect(group(page).getByRole('button', { name: NAME })).toContainText("The list couldn't be fetched")
  await screenshot(page, 'not-fetched')

  await testbed.sim('name-lists', '--made-up', '5000')
  await testbed.request('POST', '/api/v1/plugins/check')
  await expect(group(page).getByRole('button', { name: NAME })).toHaveText(`${NAME}›`)
  await expect.poll(() => answered(testbed, TABLET)).toBe('refused')
  await group(page).getByRole('button', { name: NAME }).click()
  await expect(value(page, 'List')).toHaveText(/^5.003 sites, /)
})
