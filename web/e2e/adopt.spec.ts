// Adoption (#205), at phone width, from first boot's Your network step: a GS1900 as it comes from the
// factory (`wrenway-sim gs1900`, its SNMP agent and its web UI) is offered Adopt on its sheet, beside
// its hand-setup steps; adopting it runs each step, shown as it goes, ends "Adopted ✓" with the admin
// password the router gave it, and the check that follows says "Settings OK ✓". One set up already
// isn't offered: the sheet says why, why adoption needs its factory settings, and how to reset it.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const GS1900 = '02:00:00:00:00:41'

/** A signed-in phone on the Your network step, with the switch's sheet open once it was heard. */
async function sheetOf(testbed: Testbed): Promise<Page> {
  await testbed.gs1900('127.0.3.41', GS1900)
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'scan' } })
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const row = page.getByRole('list', { name: 'Network' }).getByRole('button', { name: /GS1900/ })
  await expect(row).toBeVisible()
  await row.click()
  return page
}

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })

test('a factory GS1900 is adopted from its sheet: each step shows as it goes, then its admin password, and its check passes', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  await page.context().grantPermissions(['clipboard-read', 'clipboard-write'], { origin: testbed.url })
  const sheet = page.getByRole('dialog')
  // Offered, with its hand-setup steps still there to choose instead.
  await expect(sheet).toContainText('The router can set up this switch itself')
  await expect(sheet).toContainText('Or set it up by hand, from its own settings page.')
  await expect(sheet.getByRole('list', { name: 'Hand-setup steps' })).toBeVisible()

  await button(page, 'Adopt').click()

  // Each step as it goes, the hand-setup steps out of the way meanwhile.
  const steps = sheet.getByRole('list', { name: 'Adoption steps' }).getByRole('listitem')
  await expect(steps).toHaveCount(8)
  await expect(sheet.getByRole('list', { name: 'Hand-setup steps' })).toHaveCount(0)
  await expect(sheet.getByText('Adopted ✓')).toBeVisible({ timeout: 60_000 })
  // The admin password it was given, with the copy icon; the router keeps it.
  type Item = { status: { adoption: { admin_password: string | null } | null } }
  const { body } = await testbed.get('/api/v1/infrastructure')
  const items = (body as { items: (Item & { status: { hardware_address: string | null } })[] }).items
  const password = items.find((i) => i.status.hardware_address === GS1900)?.status.adoption?.admin_password
  expect(password).toMatch(/^[a-z2-9]{16}$/)
  await expect(sheet.getByText(password!, { exact: true })).toBeVisible()
  await sheet.getByRole('button', { name: 'Copy admin password' }).click()
  expect(await page.evaluate(() => navigator.clipboard.readText())).toBe(password)
  // The router checked it as it would one set up by hand: every step reads back.
  await expect(button(page, 'Settings OK ✓')).toBeVisible({ timeout: 30_000 })
})

test('a GS1900 set up already is not offered: the sheet says why, why adoption needs its factory settings, and how to reset it', async ({ testbed }) => {
  await testbed.start()
  const page = await sheetOf(testbed)
  const sheet = page.getByRole('dialog')
  await expect(button(page, 'Adopt')).toBeVisible()
  // Someone set it up by hand meanwhile: it answers another community besides public.
  await testbed.sim('community', GS1900, 'another-community', '--public')

  // A check reads it again, and finds it set up.
  await button(page, 'Check settings').click()

  await expect(sheet.getByRole('heading', { name: 'Adopting needs a factory reset' })).toBeVisible()
  await expect(sheet).toContainText("It isn't at its factory settings: it has another SNMP community.")
  await expect(sheet).toContainText('The router adopts a switch only at its factory settings')
  await expect(sheet).toContainText('Hold its RESTORE button (RESET on older units) for about 10 seconds, until the SYS light blinks')
  await expect(sheet).toContainText('Then check its settings again, and Adopt shows here.')
  await expect(button(page, 'Adopt')).toHaveCount(0)
  await expect(sheet.getByRole('list', { name: 'Hand-setup steps' })).toBeVisible()

  // Reset as the sheet says (the simulator's power cycle brings back its factory settings), and a
  // check offers Adopt again.
  await testbed.sim('power-cycle', GS1900)
  await page.getByRole('button', { name: /^Check (settings|again)/ }).click()
  await expect(button(page, 'Adopt')).toBeVisible({ timeout: 30_000 })
  await expect(sheet.getByRole('heading', { name: 'Adopting needs a factory reset' })).toHaveCount(0)
})
