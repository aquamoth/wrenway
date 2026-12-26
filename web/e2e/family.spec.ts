// The Family tab at phone width: the access groups, live from the appliance, each opening its own
// bottom sheet with its devices. Home is renamed in place; Visitors, Untrusted and the Black hole keep
// their names, and no built-in group can be deleted. A group of the owner's own is created with New
// group, renamed in its sheet, and deleted there, its devices moving to the group the owner picks.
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

test('each group counts its own devices, and its sheet lists them, live as one moves', async ({ testbed }) => {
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

  await testbed.request('PATCH', `/api/v1/devices/${laptop}`, { spec: { group: 'visitors' } })

  await expect(home.getByRole('button', { name: /laptop/ })).toHaveCount(0)
  await expect(card(page, /Visitors/)).toContainText('2 devices')
})

test('Home is renamed in place, another signed-in phone has it within a second, and it survives a restart', { tag: '@timing' }, async ({ testbed }) => {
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
    await expect(sheet.getByRole('textbox', { name: 'Name' })).toHaveCount(0)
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
  await testbed.activate()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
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

test("a group's subnet and VLAN ID wait behind Technical, are changed in place, and a clash is refused in the appliance's words", async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await onFamily(testbed)
  await card(page, /Home/).click()
  const home = page.getByRole('dialog', { name: 'Home' })
  const subnet = home.getByRole('textbox', { name: 'Subnet' })
  const vlan = home.getByRole('textbox', { name: 'VLAN ID' })
  const technical = home.getByRole('button', { name: 'Technical' })

  // Closed at first: technical, for fitting the group to a network or a switch already set up.
  await expect(technical).toHaveAttribute('aria-expanded', 'false')
  await expect(subnet).toHaveCount(0)
  await technical.click()
  // What the appliance picked: a random 192.168.x.0/24, and Home's VLAN, the first, 10.
  await expect(subnet).toHaveValue(/^192\.168\.\d+\.0\/24$/)
  await expect(vlan).toHaveValue('10')

  await subnet.fill('10.20.30.0/24')
  await subnet.press('Enter')
  await expect.poll(async () => spec(testbed).then((s) => s.subnet)).toBe('10.20.30.0/24')

  // Visitors' VLAN: refused, the field outlined red, and the words in the notification bar.
  await vlan.fill('20')
  await vlan.press('Enter')
  await expect(page.getByRole('alert')).toHaveText('VLAN 20 is in use by access group "Visitors".')
  await expect(vlan).toHaveAttribute('aria-invalid', 'true')
  expect((await spec(testbed)).vlan).toBe(10)

  // Home has management access, so a new VLAN is risky: this page confirms it once it gets through.
  await vlan.fill('70')
  await vlan.press('Enter')
  await expect(vlan).toHaveAttribute('aria-invalid', 'false')
  await expect.poll(async () => spec(testbed).then((s) => s.vlan)).toBe(70)
  await expect.poll(async () => (await testbed.request('GET', '/api/v1/changesets/pending')).status, { timeout: 10_000 }).toBe(404)
})

/** Home's spec, as the appliance has it. */
async function spec(testbed: Testbed): Promise<{ subnet?: string; vlan?: number }> {
  const { body } = await testbed.request('GET', '/api/v1/groups/home')
  return (body as { spec: { subnet?: string; vlan?: number } }).spec
}

test('the owner creates a group with New group, renames it in its sheet, and deleting it asks where its devices go', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const tablet = await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  const page = await onFamily(testbed)

  await page.getByRole('button', { name: '+ New group' }).click()
  const create = page.getByRole('dialog', { name: 'New group' })
  await expect(create.getByRole('button', { name: 'Create · needs a name' })).toBeDisabled()
  await create.getByRole('textbox', { name: 'Name' }).fill('Home')
  await create.getByRole('button', { name: 'Create' }).click()
  await expect(create.getByRole('button', { name: 'Create · There is an access group called "Home" already.' })).toBeVisible()
  await create.getByRole('textbox', { name: 'Name' }).fill('Kids')
  await create.getByRole('button', { name: 'Create' }).click()
  await expect(create).toBeHidden()

  // Listed after Home, with no devices yet.
  const cards = page.getByRole('main').getByRole('button', { name: /devices?$/ })
  await expect(cards).toHaveCount(4)
  await expect(cards.nth(1)).toContainText('Kids')
  await expect(cards.nth(1)).toContainText('0 devices')
  const { body: groups } = await testbed.get('/api/v1/groups')
  const kids = (groups as { items: { id: string; spec: { name: string } }[] }).items.find((g) => g.spec.name === 'Kids')!
  expect(kids.id).toBe('1')
  await testbed.request('PATCH', `/api/v1/devices/${tablet}`, { spec: { group: kids.id } })
  await expect(card(page, /Kids/)).toContainText('1 device')

  await card(page, /Kids/).click()
  const sheet = page.getByRole('dialog', { name: 'Kids' })
  await sheet.getByRole('textbox', { name: 'Name' }).fill('Children')
  await sheet.getByRole('textbox', { name: 'Name' }).press('Enter')
  await expect(card(page, /Children/)).toBeAttached()

  await page.getByRole('dialog', { name: 'Children' }).getByRole('button', { name: 'Delete group' }).click()
  const ask = page.getByRole('alertdialog', { name: 'Delete Children?' })
  await expect(ask.getByRole('radio', { name: /Untrusted/ })).toHaveAttribute('aria-checked', 'true')
  await expect(ask.getByRole('radio', { name: /Children/ })).toHaveCount(0)
  await ask.getByRole('radio', { name: /Visitors/ }).click()
  await ask.getByRole('button', { name: 'Delete', exact: true }).click()

  await expect(ask).toBeHidden()
  await expect(page.getByRole('dialog', { name: 'Children' })).toBeHidden()
  await expect(card(page, /Children/)).toHaveCount(0)
  await expect(card(page, /Visitors/)).toContainText('1 device')
  expect((await testbed.get(`/api/v1/devices/${tablet}`)).body).toMatchObject({ spec: { group: 'visitors' } })
})
