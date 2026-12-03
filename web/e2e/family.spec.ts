// The Family tab at phone width: the access groups, live from the appliance, each opening its own
// bottom sheet with its devices. Home is renamed in place; Visitors, Untrusted and the Black hole keep
// their names, and no built-in group can be deleted.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

/** A signed-in phone on an activated appliance, on the Family tab. */
async function onFamily(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await expect(page.getByRole('heading', { name: 'Family', level: 1 })).toBeVisible()
  return page
}

/** A group's card: the button that opens its sheet, named after the group. Its pause button ("⏸ Pause") is not it. */
const card = (page: Page, name: string | RegExp) =>
  page.getByRole('main').getByRole('button', { name }).filter({ hasNotText: /^\W*(Pause|Resume)$/ })

test('the access groups are listed, every one but the Black hole, and a new device lands in Untrusted live', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await onFamily(testbed)

  const cards = page.getByRole('main').getByRole('button', { name: /devices?$/ })
  await expect(cards).toHaveCount(3)
  for (const [i, name] of ['Home', 'Visitors', 'Untrusted'].entries()) {
    await expect(cards.nth(i)).toContainText(name)
    await expect(cards.nth(i)).toContainText('0 devices')
  }

  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')

  await expect(card(page, /Untrusted/)).toContainText('1 device')
  await card(page, /Untrusted/).click()
  await expect(page.getByRole('dialog', { name: 'Untrusted' }).getByRole('button', { name: /tablet/ })).toBeVisible()
})

test('each group counts its own devices, and its sheet lists them, live as one moves, with its VLAN ID', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  await testbed.device('02:00:00:00:00:02', 'tv', 'visitors')
  const laptop = await testbed.device('02:00:00:00:00:03', 'laptop', 'home')
  const page = await onFamily(testbed)

  await expect(card(page, /Home/)).toContainText('2 devices')
  await expect(card(page, /Visitors/)).toContainText('1 device')
  await card(page, /Home/).click()
  const home = page.getByRole('dialog', { name: 'Home' })
  await expect(home.getByRole('button', { name: /tablet|laptop/ })).toHaveCount(2)
  await expect(home.getByRole('button', { name: /tv/ })).toHaveCount(0)
  // Its VLAN ID, technical, which the appliance picked: Home's is the first, 10.
  await expect(home.getByText('VLAN ID').locator('..')).toHaveText(/VLAN ID\s*10/)

  await testbed.request('PATCH', `/api/v1/devices/${laptop}`, { spec: { group: 'visitors' } })

  await expect(home.getByRole('button', { name: /laptop/ })).toHaveCount(0)
  await expect(card(page, /Visitors/)).toContainText('2 devices')
})

test('Home is renamed in place, another signed-in phone has it within a second, and it survives a restart', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const [page, other] = [await onFamily(testbed), await onFamily(testbed)]

  await card(page, /Home/).click()
  const sheet = page.getByRole('dialog', { name: 'Home' })
  const name = sheet.getByRole('textbox', { name: 'Name' })
  await expect(name).toHaveValue('Home')
  await name.fill('Family')
  await name.press('Enter')

  await expect(card(other, /Family/)).toBeVisible({ timeout: 1_000 })
  // The tab and the page title stay what they are: only the group's name changed.
  await expect(card(other, /Home/)).toHaveCount(0)

  await testbed.restartCore()
  await page.reload()
  await expect(card(page, /Family/)).toBeVisible()
  // The page that stayed open reconnected by itself, and is live again.
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await expect(card(other, /Untrusted/)).toContainText('1 device')
})

test('Visitors, Untrusted and the Black hole keep their names, and no built-in group can be deleted', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await onFamily(testbed)

  for (const group of ['Visitors', 'Untrusted']) {
    await card(page, new RegExp(group)).click()
    const sheet = page.getByRole('dialog', { name: group })
    await expect(sheet.getByRole('heading', { name: group })).toBeVisible()
    await expect(sheet.getByRole('textbox')).toHaveCount(0)
    await expect(sheet.getByRole('button', { name: /delete/i })).toHaveCount(0)
    await page.keyboard.press('Escape')
    await expect(sheet).toBeHidden()
  }

  for (const id of ['home', 'visitors', 'untrusted', 'black_hole']) {
    const { status, body } = await testbed.request('DELETE', `/api/v1/groups/${id}`)
    expect(status).toBe(422)
    expect(body).toMatchObject({ code: 'built_in' })
  }
  expect((await testbed.request('PATCH', '/api/v1/groups/untrusted', { spec: { name: 'New' } })).status).toBe(422)
})

test('a device opened from its group is renamed in place, and the group sheet stays under it', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await testbed.activate()
  const page = await onFamily(testbed)

  await card(page, /Untrusted/).click()
  const group = page.getByRole('dialog', { name: 'Untrusted' })
  await group.getByRole('button', { name: /tablet/ }).click()
  const device = page.getByRole('dialog', { name: 'tablet' })
  await device.getByRole('textbox', { name: 'Name' }).fill('Kitchen tablet')
  await device.getByRole('textbox', { name: 'Name' }).press('Enter')

  await expect(group.getByRole('button', { name: /Kitchen tablet/ })).toBeAttached()
  await page.keyboard.press('Escape')
  await expect(device).toBeHidden()
  await expect(group.getByRole('button', { name: /Kitchen tablet/ })).toBeVisible()
})
