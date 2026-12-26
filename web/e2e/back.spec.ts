// The browser's Back and Forward (#476): between the tabs that were opened, and first off the sheets
// and the confirmation dialog that lie over one.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

const tap = (page: Page, tab: string) => page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: tab }).click()

/** Waits until the page shows `tab`, with its address. */
async function expectTab(page: Page, tab: string) {
  await expect(page.getByRole('heading', { name: tab, level: 1 })).toBeVisible()
  await expect(page).toHaveURL(new RegExp(`#${tab.toLowerCase()}$`))
}

/** A phone on the Home tab, having come from a page of its own, so a Back too many shows. */
async function onHome(testbed: Testbed) {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  return page
}

test('Back and Forward go between the tabs that were opened, and a tap on the tab already shown adds nothing', async ({ testbed }) => {
  const page = await onHome(testbed)
  await tap(page, 'Family')
  await expectTab(page, 'Family')
  await tap(page, 'Network')
  await expectTab(page, 'Network')
  await tap(page, 'Network')

  await page.goBack()
  await expectTab(page, 'Family')
  await page.goBack()
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  await expect(page).toHaveURL(`${testbed.url}/`)
  await page.goForward()
  await expectTab(page, 'Family')
})

test('Back cancels a dialog, then dismisses the sheets one at a time, and only then leaves the tab', async ({ testbed }) => {
  const page = await onHome(testbed)
  await tap(page, 'Family')
  await page.getByRole('main').getByRole('button', { name: /^Home/ }).click()
  const group = page.getByRole('dialog', { name: 'Home' })
  await group.getByRole('button', { name: /tablet/ }).click()
  const device = page.getByRole('dialog', { name: 'tablet' })
  await device.getByRole('button', { name: 'Forget this device' }).click()
  const ask = page.getByRole('alertdialog', { name: 'Forget tablet?' })
  await expect(ask).toBeVisible()

  await page.goBack()
  await expect(ask).toBeHidden()
  await expect(device).toBeVisible()
  await page.goBack()
  await expect(device).toBeHidden()
  await expect(group).toBeVisible()
  await page.goBack()
  await expect(group).toBeHidden()
  await expectTab(page, 'Family')
  await page.goBack()
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
})

test('a sheet dismissed any other way, or by a reload, leaves nothing to go back through', async ({ testbed }) => {
  const page = await onHome(testbed)
  await tap(page, 'Devices')
  const row = page.getByRole('main').getByRole('button', { name: /tablet/ })
  const sheet = page.getByRole('dialog', { name: 'tablet' })

  await row.click()
  await expect(sheet).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()
  await page.goBack()
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()

  // A reload takes the sheet away, and Forget takes the dialog and the sheet at once.
  await tap(page, 'Devices')
  await row.click()
  await expect(sheet).toBeVisible()
  await page.reload()
  await expectTab(page, 'Devices')
  await expect(sheet).toBeHidden()
  await row.click()
  await sheet.getByRole('button', { name: 'Forget this device' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Forget', exact: true }).click()
  await expect(sheet).toBeHidden()
  await page.goBack()
  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()

  // A sheet's action that leads to another tab: Back returns to the tab, without the sheet.
  await tap(page, 'Network')
  const router = page.getByRole('dialog', { name: 'Router' })
  await page.getByRole('main').getByRole('button', { name: /^Router/ }).click()
  await router.getByRole('button', { name: 'Settings' }).click()
  await expectTab(page, 'Settings')
  await page.goBack()
  await expectTab(page, 'Network')
  await expect(router).toBeHidden()
})

test('Back leaves a sheet that can’t be dismissed where it is', async ({ testbed }) => {
  const page = await onHome(testbed)
  await tap(page, 'Settings')
  await page.getByRole('main').getByRole('button', { name: /^Restart/ }).click()
  const sheet = page.getByRole('dialog', { name: 'Restart' })
  testbed.holdCore()
  await sheet.getByRole('button', { name: 'Restart now' }).click()
  await expect(sheet.getByRole('button', { name: 'Restarting…' })).toBeVisible()

  for (let i = 0; i < 3; i++) {
    await page.goBack()
    await expect.poll(() => page.evaluate(() => (history.state as { over?: string } | null)?.over)).toBeTruthy()
    await expectTab(page, 'Settings')
    await expect(sheet).toBeVisible()
  }
})
