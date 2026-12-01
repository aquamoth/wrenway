// The lockout rules at phone width: nobody pauses or moves the device they are using, or pauses the
// access group it is in. The page tells these beforehand, so it never offers them: each such control
// is grayed out and does nothing, with the appliance's words for why as its tooltip, and nothing
// shows over the screen. The same changes to another device or group go through. A refusal the page
// couldn't foresee still shows, near the top of the screen, clear of an open sheet's controls, and a
// tap on it dismisses only it.
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

async function onTab(page: Page, tab: string, heading: string) {
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: tab }).click()
  await expect(page.getByRole('heading', { name: heading, level: 1 })).toBeVisible()
}

/** The refusal the page shows, by the start of its message. */
const refusal = (page: Page, text: string) => page.getByRole('alert').filter({ hasText: text })

test('on the tablet, pausing or moving the tablet and pausing Home are grayed out with the appliance’s words, and the laptop is paused', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.device(LAPTOP, 'laptop', 'home')
  const page = await testbed.phone({ signedIn: true, device: TABLET })

  await onTab(page, 'Devices', 'Devices')
  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  const sheet = page.getByRole('dialog', { name: 'tablet' })
  const pause = sheet.getByRole('button', { name: 'Pause tablet' })
  await expect(pause).toBeInViewport({ ratio: 1 })
  await page.waitForFunction(() => document.getAnimations().length === 0)

  await expect(pause).toBeDisabled()
  await expect(pause).toHaveAttribute('title', '"tablet" is the device you are using: pausing it would cut you off, so you can\'t pause it.')
  await pause.click({ force: true })

  const visitors = sheet.getByRole('radio', { name: /Visitors/ })
  await expect(visitors).toBeDisabled()
  await expect(visitors).toHaveAttribute(
    'title',
    '"tablet" is the device you are using: moving it to access group "Visitors" could cut you off, so you can\'t move it.',
  )
  await visitors.click({ force: true })
  await expect(sheet.getByRole('radio', { name: /Home/ })).toHaveAttribute('aria-checked', 'true')
  await expect(page.getByRole('alert'), 'nothing was asked, so nothing was refused').toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()

  await onTab(page, 'Family', 'Family Wi-Fi')
  const pauseHome = page.getByRole('main').getByRole('button', { name: 'Pause Home' })
  await expect(pauseHome).toBeDisabled()
  await expect(pauseHome).toHaveAttribute(
    'title',
    'The device you are using, "tablet", is in access group "Home": pausing the group would cut you off, so you can\'t pause it.',
  )
  await pauseHome.click({ force: true })
  await expect(page.getByRole('dialog'), 'a tap on it opens no sheet either').toHaveCount(0)
  await expect(page.getByRole('main').getByRole('button', { name: 'Pause Visitors' })).toBeEnabled()
  expect((await testbed.get('/api/v1/groups/home')).body).toMatchObject({ spec: { paused: false } })

  await onTab(page, 'Devices', 'Devices')
  await page.getByRole('main').getByRole('button', { name: /laptop/ }).click()
  const laptop = page.getByRole('dialog', { name: 'laptop' })
  for (const group of ['Home', 'Visitors', 'Untrusted', 'Black hole']) await expect(laptop.getByRole('radio', { name: group })).toBeEnabled()
  await laptop.getByRole('button', { name: 'Pause laptop' }).click()

  await expect(laptop.getByRole('button', { name: 'Resume laptop' })).toBeVisible()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability.paused).toEqual([LAPTOP])
})

test('a refusal the page couldn’t foresee shows clear of the sheet’s controls, and a tap on it dismisses only it', async ({ testbed }) => {
  await testbed.start()
  await testbed.savePassword()
  await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'devices' } })
  await testbed.device(TABLET, 'tablet')
  const page = await testbed.phone({ signedIn: true })
  // The appliance refuses the move for a reason the page has no way to know.
  const message = 'The appliance refused this move.'
  await page.route('**/api/v1/devices/*', (route) =>
    route.request().method() === 'PATCH'
      ? route.fulfill({ status: 422, contentType: 'application/json', body: JSON.stringify({ code: 'example', message }) })
      : route.fallback(),
  )
  await page.goto('/')
  await page.getByRole('button', { name: /tablet/ }).click()
  const sheet = page.getByRole('dialog', { name: 'tablet' })
  const done = sheet.getByRole('button', { name: 'Done' })
  const groups = sheet.getByRole('radiogroup', { name: 'Access group' })
  await expect(done).toBeInViewport({ ratio: 1 })
  await page.waitForFunction(() => document.getAnimations().length === 0)

  await groups.getByRole('radio', { name: 'Visitors' }).click()

  const shown = refusal(page, message)
  await expect(shown).toBeVisible()
  const note = (await shown.getByText(message).boundingBox())!
  for (const control of [done, groups, sheet.getByRole('textbox', { name: 'Name' })]) {
    const box = (await control.boundingBox())!
    expect(note.y + note.height <= box.y || box.y + box.height <= note.y, 'it covers none of the sheet’s controls').toBe(true)
  }

  await shown.getByText(message).click()
  await expect(shown).toBeHidden()
  await expect(sheet, 'the tap went to the refusal alone').toBeVisible()
  await expect(groups.getByRole('radio', { name: 'Untrusted' })).toBeChecked()

  await done.click()
  await expect(sheet).toBeHidden()
})

test('on the tablet, a rollback that moves the tablet back to Untrusted is made, through the confirm window', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  // At revision 1, Activate, nobody had moved the tablet yet: it was in Untrusted.
  await testbed.device(TABLET, 'tablet', 'home')
  const page = await testbed.phone({ signedIn: true, device: TABLET })
  await page.goto('/')
  await page.getByRole('main').getByRole('button', { name: 'History' }).click()
  const rows = page.getByRole('dialog', { name: 'History' }).getByRole('listitem')
  await expect(rows).toHaveText([/^Revision 2 Moved device "tablet" to Home/, /^Revision 1 Activated/])

  await rows.last().getByRole('button').click()
  await page.getByRole('dialog', { name: 'Revision 1' }).getByRole('button', { name: 'Roll back to revision 1' }).click()

  // A setup that worked once: the appliance makes it, and the page confirms it once it reconnects.
  await expect(rows).toHaveText([/^Revision 3 Rolled back to revision 1/, /^Revision 2 Moved device "tablet" to Home/, /^Revision 1 Activated/])
  await expect(refusal(page, 'moving it')).toHaveCount(0)
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).rate_limits.groups[0].devices).toEqual([TABLET])
})
