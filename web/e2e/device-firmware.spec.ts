// Newer firmware for an adopted switch or access point (#416), at phone width, on its sheet: the version
// it runs, the newer one its maker has out (`wrenway-sim device-firmware`), which the router looks up as
// the sheet opens, and Upgrade, whose ring shows how far it is. One that fails says why, and can be tried
// again; the admin password is the same throughout.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const SWITCH = '02:00:00:00:00:31'
const NWA = '02:00:00:00:00:61'

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })

/** A phone on the Your network step, with the sheet of the item called `name` open. */
async function sheetOf(testbed: Testbed, name: RegExp): Promise<Page> {
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('list', { name: 'Network' }).getByRole('button', { name }).click()
  return page
}

test('an adopted OpenWrt switch is told of a newer release, says why its upgrade failed, and is upgraded', async ({ testbed }) => {
  test.slow()
  await testbed.start()
  await testbed.openwrt(SWITCH, 2)
  await testbed.sim('device-firmware', 'openwrt', '25.12.7')
  const page = await sheetOf(testbed, /Switch 00:31/)
  const sheet = page.getByRole('dialog')
  const details = sheet.getByRole('region', { name: 'Details' })
  await button(page, 'Adopt').click()
  await expect(details).toContainText('SetupAdopted ✓', { timeout: 60_000 })

  // Looked up as it is adopted, its sheet open.
  await expect(details).toContainText('Firmware25.12.6')
  await expect(details).toContainText('Newer firmware25.12.7')
  await sheet.getByRole('button', { name: 'Show admin password' }).click()
  const shown = sheet.getByLabel('Admin password', { exact: true })
  await expect(shown).not.toContainText('•')
  const password = await shown.textContent()

  await testbed.sim('device-firmware', 'goes', SWITCH, 'refused')
  await button(page, 'Upgrade to 25.12.7').click()
  await expect(sheet.getByText(/^The upgrade to 25\.12\.7 failed: /)).toBeVisible({ timeout: 30_000 })

  await testbed.sim('device-firmware', 'goes', SWITCH, 'well')
  await button(page, 'Upgrade to 25.12.7').click()
  await expect(sheet.getByRole('progressbar', { name: 'Upgrading' })).toBeVisible()
  await expect(details).toContainText('SetupUpgrading…')
  await expect(button(page, 'Un-adopt')).toHaveCount(0)
  await expect(details).toContainText('Firmware25.12.7', { timeout: 60_000 })
  await expect(details).toContainText('SetupAdopted ✓')
  await expect(details).not.toContainText('Newer firmware')
  await expect(sheet.getByText(/The upgrade to/)).toHaveCount(0)
  await expect(shown).toHaveText(password!)
})

test('an adopted Zyxel NWA is upgraded to the version Zyxel has out', async ({ testbed }) => {
  test.slow()
  await testbed.start()
  await testbed.zyxelNwa(NWA, 2, 'label-password')
  await testbed.sim('device-firmware', 'zyxel', 'V7.12(ACGE.1)')
  const page = await sheetOf(testbed, /NWA50AX PRO/)
  const sheet = page.getByRole('dialog', { name: 'NWA50AX PRO 00:61' })
  const details = sheet.getByRole('region', { name: 'Details' })
  await sheet.getByRole('textbox', { name: 'Password on its label' }).fill('label-password')
  await button(page, 'Adopt').click()
  await expect(details).toContainText('SetupAdopted ✓', { timeout: 60_000 })
  await button(page, 'Upgrade to V7.12(ACGE.1)').click()
  await expect(sheet.getByRole('progressbar', { name: 'Upgrading' })).toBeVisible()
  await expect(details).toContainText('FirmwareV7.12(ACGE.1)', { timeout: 60_000 })
  await expect(details).toContainText('SetupAdopted ✓')
})
