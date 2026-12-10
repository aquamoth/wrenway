// Icons for devices and access groups at phone width (#223), from Tabler Icons, bundled with the web
// UI. A device's icon is picked on its sheet, from the likely ones or by a search, and shows on the
// Network tab's map at once; its default comes back from the picker; a name the web UI doesn't know
// draws the default. A group's icon is picked on its sheet, and shows on its card and in the map's
// mark of its devices. The pack's licence is in the web UI's third-party notices. Which names the
// appliance takes is the core's API tests' (crates/core/tests/api/icons.rs); the picker's search
// the unit tests' (src/icons/search.test.ts).
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const DESKTOP = '02:00:00:00:00:01'

const map = (page: Page) => page.getByRole('list', { name: 'Network' })
/** The device named `name` on the map, as a control. */
const onMap = (page: Page, name: string) => map(page).getByRole('button', { name: new RegExp(`^${name} `) })
/** The icon drawn for `name` (such as `tabler:device-laptop`) inside `place`. */
const icon = (place: ReturnType<Page['locator']>, name: string) => place.locator(`svg[data-icon="${name}"]`)

/** An activated appliance with the desktop in Home, alone on port 2, and a signed-in phone on the Network tab. */
async function desktopOnTheMap(testbed: Testbed): Promise<{ page: Page; id: string }> {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const id = await testbed.device(DESKTOP, 'desktop', 'home')
  await testbed.sim('lease', DESKTOP, '--port', '2')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#network')
  await expect(onMap(page, 'desktop')).toBeVisible()
  return { page, id }
}

test('a device’s icon is picked by a search on its sheet and shows on the map, and the picker gives its default back', async ({ testbed }) => {
  const { page, id } = await desktopOnTheMap(testbed)
  await expect(icon(onMap(page, 'desktop'), 'tabler:devices')).toBeVisible()

  await onMap(page, 'desktop').click()
  const sheet = page.getByRole('dialog', { name: 'desktop' })
  await sheet.getByRole('button', { name: 'Change icon' }).click()
  const picker = page.getByRole('dialog', { name: 'Choose an icon' })
  await expect(picker.getByRole('region', { name: 'Likely' }).getByRole('button', { name: 'device-laptop', exact: true })).toBeVisible()
  await picker.getByRole('searchbox', { name: 'Search icons' }).fill('laptop')
  await picker.getByRole('region', { name: 'Found' }).getByRole('button', { name: 'device-laptop', exact: true }).click()

  await expect(picker).toHaveCount(0)
  await expect(icon(sheet.getByRole('button', { name: 'Change icon' }), 'tabler:device-laptop')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(icon(onMap(page, 'desktop'), 'tabler:device-laptop')).toBeVisible()
  expect(((await testbed.get(`/api/v1/devices/${id}`)).body as { spec: { icon?: string } }).spec.icon).toBe('tabler:device-laptop')

  await onMap(page, 'desktop').click()
  await sheet.getByRole('button', { name: 'Change icon' }).click()
  await picker.getByRole('button', { name: 'Use the default icon' }).click()
  await expect(picker).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(icon(onMap(page, 'desktop'), 'tabler:devices')).toBeVisible()
})

test('a device’s icon set elsewhere shows live, one in a lazily loaded chunk too, and one the web UI doesn’t know draws the default', async ({ testbed }) => {
  const { page, id } = await desktopOnTheMap(testbed)

  // Not among the icons in the main bundle: its chunk loads to draw it.
  expect((await testbed.request('PATCH', `/api/v1/devices/${id}`, { spec: { icon: 'tabler:device-nintendo' } })).status).toBe(200)
  await expect(icon(onMap(page, 'desktop'), 'tabler:device-nintendo')).toBeVisible()

  expect((await testbed.request('PATCH', `/api/v1/devices/${id}`, { spec: { icon: 'tabler:no-such-icon' } })).status).toBe(200)
  await expect(icon(onMap(page, 'desktop'), 'tabler:devices')).toBeVisible()
})

test('a group’s icon is picked from the likely ones on its sheet, and shows on its card and in its devices’ marks on the map', async ({ testbed }) => {
  const { page } = await desktopOnTheMap(testbed)
  await expect(icon(onMap(page, 'desktop'), 'tabler:home')).toBeVisible()

  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  const card = page.getByRole('main').getByRole('button', { name: /^Home/ })
  await card.click()
  const sheet = page.getByRole('dialog', { name: 'Home' })
  await sheet.getByRole('button', { name: 'Change icon' }).click()
  const picker = page.getByRole('dialog', { name: 'Choose an icon' })
  await picker.getByRole('region', { name: 'Likely' }).getByRole('button', { name: 'mood-kid', exact: true }).click()
  await expect(picker).toHaveCount(0)
  await page.keyboard.press('Escape')

  await expect(icon(page.getByRole('main'), 'tabler:mood-kid')).toBeVisible()
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Network' }).click()
  await expect(icon(onMap(page, 'desktop'), 'tabler:mood-kid')).toBeVisible()
})

test('the web UI’s third-party notices carry the icon pack’s licence', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()

  const answer = await page.goto('/third-party-notices.txt')

  expect(answer?.status()).toBe(200)
  const text = (await answer?.text()) ?? ''
  expect(text).toMatch(/^@tabler\/icons \d+\.\d+\.\d+ \(MIT\)$/m)
  expect(text).toContain('Permission is hereby granted, free of charge')
})
