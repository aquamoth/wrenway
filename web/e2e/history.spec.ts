// The history at phone width: every change applied since Activate is a revision, and the list of
// revisions is the activity log. The Home tab's History tile opens it in a bottom sheet, newest
// first, each with its number in the first column, what changed, when and who; a new one arrives
// live, and the list survives a restart of the core.
import type { Locator, Page } from '@playwright/test'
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

  await expect(rows).toHaveText([/^Revision 2 Moved device "tablet" to Home/, /^Revision 1 Activated/])
  for (const row of await rows.all()) {
    await expect(row).toContainText(/\d{4}.* · root, web UI/)
  }

  await testbed.request('PATCH', '/api/v1/groups/home', { spec: { name: 'Family' } })

  await expect(rows).toHaveText([/^Revision 3 Renamed access group "Home" to "Family"/, /^Revision 2 Moved device "tablet" to Home/, /^Revision 1 Activated/])
})

/** A History row's number, as seen: the muted number in its first column. */
const number = (row: Locator) => row.getByText(/^Revision \d+$/)

/** Where the drawn text of a History row's number ends, from the left of the screen. */
const numberEnds = (row: Locator) =>
  number(row).evaluate((el) => {
    const range = document.createRange()
    range.selectNodeContents(el.lastChild!)
    return Math.round(range.getBoundingClientRect().right)
  })

test('each revision shows its number in the first column, lined up, and a rollback names a number the list shows', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  // Revisions 3 to 10: one- and two-digit numbers in the same list.
  for (const name of ['Ash', 'Birch', 'Cedar', 'Elm', 'Fir', 'Larch', 'Oak', 'Pine']) {
    await testbed.request('PATCH', '/api/v1/groups/home', { spec: { name } })
  }
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const rows = await openHistory(page)
  await expect(rows).toHaveCount(10)
  await expect(rows.first()).toHaveText(/^Revision 10 Renamed access group "Oak" to "Pine"/)

  const ends = new Set<number>()
  for (const [n, row] of (await rows.all()).entries()) {
    await expect(number(row), 'its number is shown').toBeVisible()
    await expect(number(row)).toHaveText(`Revision ${10 - n}`)
    const shown = (await number(row).boundingBox())!
    const summary = (await row.getByText(/^(Renamed|Moved|Activated)/).boundingBox())!
    expect(shown.x + shown.width, 'the number is the first column, left of what changed').toBeLessThanOrEqual(summary.x)
    ends.add(await numberEnds(row))
  }
  expect(ends.size, 'the numbers are right-aligned: 9 lines up under 10').toBe(1)

  await rows.filter({ has: page.getByText(/^Revision 9$/) }).getByRole('button').click()
  await page.getByRole('dialog', { name: 'Revision 9' }).getByRole('button', { name: 'Roll back to revision 9' }).click()

  await expect(rows.first()).toHaveText(/^Revision 11 Rolled back to revision 9/)
  const named = /revision (\d+)/.exec((await rows.first().getByText(/^Rolled back/).textContent())!)![1]
  await expect(number(rows.filter({ hasText: `Renamed access group "Larch" to "Oak"` })), 'the revision it names is in the list, by that number').toHaveText(`Revision ${named}`)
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
  await expect(rows).toHaveText([/^Revision 2 Renamed device "tablet" to "Kitchen tablet"/, /^Revision 1 Activated/])
})

/** What a sheet says, and Roll back's tooltip, when the router is already as at its revision. */
const ALREADY = 'Nothing would change: the router is already set up as at this revision.'

test('Roll back is ruled out for a revision the router is already set up as, such as after a change undone by hand', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
  // Revisions 3 to 5: Home renamed "Family", then "Ash", then "Family" again, which undoes 4 by hand.
  for (const name of ['Family', 'Ash', 'Family']) {
    await testbed.request('PATCH', '/api/v1/groups/home', { spec: { name } })
  }
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const rows = await openHistory(page)
  await expect(rows).toHaveCount(5)
  const sheet = (id: string) => page.getByRole('dialog', { name: `Revision ${id}` })
  const rollBack = (id: string) => sheet(id).getByRole('button', { name: `Roll back to revision ${id}` })
  const open = (id: string) => rows.filter({ has: page.getByText(new RegExp(`^Revision ${id}$`)) }).getByRole('button').click()

  await open('3')

  // Once the sheet is up: it slides up from below the screen.
  await expect(rollBack('3')).toBeInViewport()
  await expect(rollBack('3')).toHaveAttribute('aria-disabled', 'true')
  await expect(rollBack('3')).toHaveAccessibleDescription(ALREADY)
  await expect(sheet('3'), 'said in the sheet too, for a phone, which has no hover').toContainText(ALREADY)
  await page.screenshot({ path: test.info().outputPath('rollback-ruled-out.png') })
  // Forced: Playwright waits for a control that is aria-disabled to be enabled before it taps it, as
  // lockout.spec.ts does.
  await rollBack('3').click({ force: true })
  await expect(sheet('3'), 'a tap does nothing').toBeVisible()
  await expect(rows).toHaveCount(5)
  await page.keyboard.press('Escape')
  await expect(sheet('3')).toBeHidden()

  await open('4')
  await expect(rollBack('4')).not.toHaveAttribute('aria-disabled')
  await expect(sheet('4')).toContainText('Everything set since then, the admin password too, goes back to how it was right after this change.')
  await rollBack('4').click()
  await expect(rows.first()).toHaveText(/^Revision 6 Rolled back to revision 4/)

  // The history heard which revisions the router is as at now.
  await open('4')
  await expect(rollBack('4')).toHaveAttribute('aria-disabled', 'true')
  await page.keyboard.press('Escape')
  await expect(sheet('4')).toBeHidden()
  await open('3')
  await expect(rollBack('3')).not.toHaveAttribute('aria-disabled')
})
