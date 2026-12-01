// The Devices step of first boot, at phone width: every device that asked for an address, live,
// each renamed in place and placed in Home, Visitors, Untrusted or the Black hole. It comes after
// the admin password, so the API needs a session. Nothing is routed until Activate, so the choices
// change nothing the simulator is handed yet.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

/** A signed-in phone on the Devices step, as the owner is once the password is saved. */
async function onDevicesStep(testbed: Testbed): Promise<Page> {
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'devices' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  return page
}

const row = (page: Page, name: string | RegExp) => page.getByRole('button', { name })

test('the scan step goes on to the Devices step, and the Devices step on to Ready', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await page.getByRole('button', { name: 'Continue without internet' }).click()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await page.getByRole('button', { name: 'Skip' }).click()

  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Ready' })).toBeVisible()
})

test('the step lists every device that asked for an address, in Untrusted, and one that asks meanwhile appears without a reload', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await testbed.sim('lease', '02:00:00:00:00:02')

  const page = await onDevicesStep(testbed)

  await expect(row(page, /tablet/)).toContainText('Untrusted')
  // A device that gave no name is named after the end of its hardware address.
  await expect(row(page, /Device 00:02/)).toContainText('Untrusted')
  await testbed.sim('lease', '02:00:00:00:00:03', '--hostname', 'laptop')
  await expect(row(page, /laptop/)).toContainText('Untrusted')
})

test('a device is renamed in place and moved to each access group, and another signed-in phone sees it at once', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  const page = await onDevicesStep(testbed)
  const other = await testbed.phone({ signedIn: true })
  await other.goto('/')
  await expect(row(other, /tablet/)).toBeVisible()

  await row(page, /tablet/).click()
  const sheet = page.getByRole('dialog')
  const name = sheet.getByRole('textbox', { name: 'Name' })
  await expect(name).toHaveValue('tablet')
  await name.fill('Kitchen tablet')
  await name.press('Enter')
  await expect(row(other, /Kitchen tablet/)).toBeVisible({ timeout: 1_000 })

  const groups = sheet.getByRole('radiogroup', { name: 'Access group' })
  const choices = groups.getByRole('radio')
  await expect(choices).toHaveCount(4)
  for (const [i, group] of ['Home', 'Visitors', 'Untrusted', 'Black hole'].entries()) {
    await expect(choices.nth(i)).toHaveAccessibleName(group)
  }
  await expect(groups.getByRole('radio', { name: 'Untrusted' })).toBeChecked()
  for (const group of ['Home', 'Visitors', 'Black hole', 'Untrusted', 'Home']) {
    await groups.getByRole('radio', { name: group }).click()
    await expect(groups.getByRole('radio', { name: group })).toBeChecked()
    await expect(row(other, /Kitchen tablet/)).toContainText(group, { timeout: 1_000 })
  }

  await sheet.getByRole('button', { name: 'Done' }).click()
  await expect(sheet).toBeHidden()
  await expect(row(page, /Kitchen tablet/)).toContainText('Home')
})

test('names and groups survive a return to the step and a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  const page = await onDevicesStep(testbed)
  await row(page, /tablet/).click()
  const sheet = page.getByRole('dialog')
  await sheet.getByRole('textbox', { name: 'Name' }).fill('Hall speaker')
  await sheet.getByRole('radio', { name: 'Visitors' }).click()
  await sheet.getByRole('button', { name: 'Done' }).click()
  await expect(row(page, /Hall speaker/)).toContainText('Visitors')

  await page.getByRole('button', { name: 'Next', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Ready' })).toBeVisible()
  await page.getByRole('button', { name: 'Back' }).click()
  await expect(row(page, /Hall speaker/)).toContainText('Visitors')

  await testbed.restartCore()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await expect(row(page, /Hall speaker/)).toContainText('Visitors')
})

test('nothing is routed before Activate: a device moved to Home stays in the setup group in what the simulator is handed', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'laptop')
  const page = await onDevicesStep(testbed)

  await row(page, /tablet/).click()
  await page.getByRole('dialog').getByRole('radio', { name: 'Home' }).click()
  await page.getByRole('dialog').getByRole('button', { name: 'Done' }).click()
  await expect(row(page, /tablet/)).toContainText('Home')

  const { reachability } = JSON.parse(await testbed.sim('show'))
  expect(reachability.groups.find((g: { id: string }) => g.id === 'setup').devices).toEqual(['02:00:00:00:00:01', '02:00:00:00:00:02'])
  expect(reachability.black_hole).toEqual([])
})

test('the access groups offered are the appliance\'s, by the names it has for them, live', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  const page = await onDevicesStep(testbed)
  await row(page, /tablet/).click()
  const groups = page.getByRole('dialog').getByRole('radiogroup', { name: 'Access group' })
  await expect(groups.getByRole('radio').first()).toHaveAccessibleName('Home')

  await testbed.request('PATCH', '/api/v1/groups/home', { spec: { name: 'Family' } })

  await expect(groups.getByRole('radio').first()).toHaveAccessibleName('Family')
  await groups.getByRole('radio', { name: 'Family' }).click()
  await expect(groups.getByRole('radio', { name: 'Family' })).toBeChecked()
  await expect(row(page, /tablet/)).toContainText('Family')
})
