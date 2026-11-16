// The history at phone width: every change applied since Activate is a revision, and the list of
// revisions is the activity log. The Home tab's History tile opens it in a bottom sheet, newest
// first, each with what changed, when and who; a new one arrives live, and the list survives a
// restart of the core.
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

/** Opens the History sheet from the Home tab, and gives its rows. */
async function openHistory(page: Page) {
  await page.getByRole('main').getByRole('button', { name: 'History' }).click()
  return page.getByRole('dialog', { name: 'History' }).getByRole('listitem')
}

test('History lists every change since Activate, newest first, with when and who, and a new one arrives live', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  const rows = await openHistory(page)

  await expect(rows).toHaveText([/^Moved device "tablet" to Home/, /^Activated/])
  for (const row of await rows.all()) {
    await expect(row).toContainText(/\d{4}.* · root, web UI$/)
  }

  await testbed.request('PATCH', '/api/v1/groups/home', { spec: { name: 'Family' } })

  await expect(rows).toHaveText([/^Renamed access group "Home" to "Family"/, /^Moved device "tablet" to Home/, /^Activated/])
})

test('a change made on the phone is in its history, and the history survives a restart of the core', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#devices')
  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  const name = page.getByRole('dialog', { name: 'tablet' }).getByRole('textbox', { name: 'Name' })
  await name.fill('Kitchen tablet')
  await name.press('Enter')
  await expect(page.getByRole('main').getByRole('button', { name: /Kitchen tablet/ })).toBeVisible()

  await testbed.restartCore()
  await page.goto('/#home')
  await page.reload()

  const rows = await openHistory(page)
  await expect(rows).toHaveText([/^Renamed device "tablet" to "Kitchen tablet"/, /^Activated/])
})
