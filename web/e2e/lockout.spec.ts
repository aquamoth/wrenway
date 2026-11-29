// The lockout rules at phone width: nobody pauses or moves the device they are using, or pauses the
// access group it is in. The appliance refuses, and the page shows the refusal's message as the
// appliance wrote it, over the screen, so nothing under it moves; the control keeps the state the
// appliance has. The same changes to another device or group go through.
import type { Locator, Page } from '@playwright/test'
import { expect, test } from './testbed'

const TABLET = '02:00:00:00:00:01'
const LAPTOP = '02:00:00:00:00:02'

async function onTab(page: Page, tab: string, heading: string) {
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: tab }).click()
  await expect(page.getByRole('heading', { name: heading, level: 1 })).toBeVisible()
}

/** Where `control` sits once the sheet it is in has finished sliding up. */
async function settled(page: Page, control: Locator) {
  await expect(control).toBeInViewport({ ratio: 1 })
  await page.waitForFunction(() => document.getAnimations().length === 0)
  return control.boundingBox()
}

/** The refusal the page shows, by the start of its message. */
const refusal = (page: Page, text: string) => page.getByRole('alert').filter({ hasText: text })

test('on the tablet, pausing or moving the tablet and pausing Home are refused with the appliance’s message, and the laptop is paused', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  await testbed.device(LAPTOP, 'laptop', 'home')
  const page = await testbed.phone({ signedIn: true, device: TABLET })

  await onTab(page, 'Devices', 'Devices')
  await page.getByRole('main').getByRole('button', { name: /tablet/ }).click()
  const sheet = page.getByRole('dialog', { name: 'tablet' })
  const head = await settled(page, sheet.getByRole('button', { name: 'Pause tablet' }))

  await sheet.getByRole('button', { name: 'Pause tablet' }).click()

  await expect(refusal(page, '"tablet" is the device you are using')).toHaveText(
    '"tablet" is the device you are using: pausing it would cut you off, so you can\'t pause it.',
  )
  await expect(sheet.getByRole('button', { name: 'Pause tablet' }), 'it still runs').toBeVisible()
  expect(await sheet.getByRole('button', { name: 'Pause tablet' }).boundingBox(), 'nothing moved').toEqual(head)

  await sheet.getByRole('radio', { name: /Visitors/ }).click()

  await expect(refusal(page, 'moving it')).toHaveText(
    '"tablet" is the device you are using: moving it to Visitors could cut you off, so you can\'t move it.',
  )
  await expect(sheet.getByRole('radio', { name: /Home/ })).toHaveAttribute('aria-checked', 'true')
  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()

  await onTab(page, 'Family', 'Family Wi-Fi')
  await page.getByRole('main').getByRole('button', { name: 'Pause Home' }).click()

  await expect(refusal(page, 'The device you are using')).toHaveText(
    'The device you are using, "tablet", is in access group "Home": pausing the group would cut you off, so you can\'t pause it.',
  )
  await expect(page.getByRole('main').getByRole('button', { name: 'Pause Home' })).toBeVisible()
  expect((await testbed.get('/api/v1/groups/home')).body).toMatchObject({ spec: { paused: false } })

  await onTab(page, 'Devices', 'Devices')
  await page.getByRole('main').getByRole('button', { name: /laptop/ }).click()
  await page.getByRole('dialog', { name: 'laptop' }).getByRole('button', { name: 'Pause laptop' }).click()

  await expect(page.getByRole('dialog', { name: 'laptop' }).getByRole('button', { name: 'Resume laptop' })).toBeVisible()
  await expect.poll(async () => JSON.parse(await testbed.sim('show')).reachability.paused).toEqual([LAPTOP])
})
