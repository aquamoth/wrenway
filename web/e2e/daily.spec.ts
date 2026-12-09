// The daily view at phone width: once the appliance is activated, the web UI opens on five tabs,
// Home, Family, Network, Devices and Settings (⚙️, last), grown from variant A of
// prototype/daily-phone-ui. Everything on them comes from the live subscription, so a device the
// simulator reports shows up with no reload.
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

const tabs = (page: Page) => page.getByRole('navigation', { name: 'Tabs' })

test('after Activate the web UI opens on the Home tab of the five, and each tab opens its page', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  const names = tabs(page).getByRole('button')
  await expect(names).toHaveText(['Home', 'Family', 'Network', 'Devices', 'Settings'].map((t) => new RegExp(t)))
  await expect(names.last(), 'the gear, bottom right').toHaveText('⚙️Settings')
  await expect(tabs(page).getByRole('button', { name: 'Home' })).toHaveAttribute('aria-current', 'page')

  for (const [tab, heading] of [['Family', 'Family'], ['Network', 'Network'], ['Devices', 'Devices'], ['Settings', 'Settings'], ['Home', 'Home']]) {
    await tabs(page).getByRole('button', { name: tab }).click()
    await expect(page.getByRole('heading', { name: heading, level: 1 })).toBeVisible()
    await expect(tabs(page).getByRole('button', { name: tab })).toHaveAttribute('aria-current', 'page')
  }
})

test('a reload stays on the tab it was on', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')

  await tabs(page).getByRole('button', { name: 'Family' }).click()
  await page.reload()

  await expect(page.getByRole('heading', { name: 'Family', level: 1 })).toBeVisible()
})

test('the Home tab counts the devices and who is online, and names the untrusted ones, all live; an untrusted one offline is hidden', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const devicesCard = page.getByRole('button', { name: /devices?\b/i }).filter({ hasText: 'online' })
  await expect(devicesCard).toContainText('0 devices')
  await expect(page.getByRole('button', { name: /untrusted device/ })).toHaveCount(0)

  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'laptop')
  await testbed.sim('lease', '02:00:00:00:00:04', '--hostname', 'phone')

  await expect(devicesCard).toContainText('3 devices')
  await expect(devicesCard).toContainText('3 online')
  await expect(page.getByRole('button', { name: /3 untrusted devices/ })).toContainText('tablet, laptop, phone')

  // The laptop, placed in Home, leaves: still counted, offline.
  await testbed.device('02:00:00:00:00:02', 'laptop', 'home')
  await testbed.sim('leave', '02:00:00:00:00:02')
  await expect(devicesCard).toContainText('2 online')
  await expect(devicesCard).toContainText('3 devices')
  const untrusted = page.getByRole('button', { name: /untrusted device/ })
  await expect(untrusted).toHaveAccessibleName(/2 untrusted devices/)
  await expect(untrusted).toContainText('tablet, phone')

  // The phone, in Untrusted, leaves: hidden, so neither counted nor named.
  await testbed.sim('leave', '02:00:00:00:00:04')
  await expect(devicesCard).toContainText('2 devices')
  await expect(devicesCard).toContainText('1 online')
  await expect(untrusted).toHaveAccessibleName(/1 untrusted device\b/)
  await expect(untrusted).toContainText('tablet')

  // The untrusted card opens Untrusted, with the devices it shows in it.
  await untrusted.click()
  const sheet = page.getByRole('dialog', { name: 'Untrusted' })
  await expect(sheet.getByRole('button', { name: /tablet/ })).toBeVisible()
  await expect(sheet.getByRole('button', { name: /phone/ })).toHaveCount(0)
  // Online again, the phone is back as it was.
  await testbed.sim('lease', '02:00:00:00:00:04', '--hostname', 'phone')
  await expect(sheet.getByRole('button', { name: /phone/ })).toContainText('Online')
  await expect(devicesCard).toContainText('3 devices')

  // A device in the Black hole is off the network for good: Home doesn't count it.
  await testbed.device('02:00:00:00:00:03', 'stranger', 'black_hole')
  await expect(untrusted).toHaveAccessibleName(/2 untrusted devices/)
  await expect(devicesCard).toContainText('3 devices')
  await expect(devicesCard).toContainText('2 online')

  // The devices card goes to the Devices tab.
  await page.keyboard.press('Escape')
  await expect(sheet).toBeHidden()
  await devicesCard.click()
  await expect(page.getByRole('heading', { name: 'Devices', level: 1 })).toBeVisible()
})
