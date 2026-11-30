// The Devices tab at phone width: every device, live. A device reported from the simulator's
// command line shows up in Untrusted, a rename reaches every other open client and survives a
// restart, and a device leaving the network shows as offline, with no reload.
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

/** Opens the web UI on the Devices tab. */
async function onDevices(page: Page) {
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await expect(page.getByRole('heading', { name: 'Devices', level: 1 })).toBeVisible()
}

const row = (page: Page, name: string | RegExp) => page.getByRole('main').getByRole('button', { name })

test('a reported device shows up live in Untrusted, and a rename reaches every client and survives a restart', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const [page, other] = [await testbed.phone({ signedIn: true }), await testbed.phone({ signedIn: true })]
  for (const p of [page, other]) {
    await onDevices(p)
    await expect(p.getByText('No devices yet.')).toBeVisible()
  }

  // Report: a device asks for an address. Appear: it shows up on both pages, with no reload.
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  for (const p of [page, other]) {
    await expect(row(p, /tablet/)).toContainText('Untrusted')
  }

  // Rename it in place on one page.
  await row(page, /tablet/).click()
  const name = page.getByRole('dialog').getByRole('textbox', { name: 'Name' })
  await expect(name).toHaveValue('tablet')
  await name.fill('Kitchen tablet')
  await name.press('Enter')

  // The other page has it within a second.
  await expect(row(other, /Kitchen tablet/)).toBeVisible({ timeout: 1_000 })

  // After a restart of the core, a fresh load still has the new name, from the store, over the
  // same certificate (the browser pinned it, so a new one would fail).
  await testbed.restartCore()
  await page.reload()
  await expect(row(page, /Kitchen tablet/)).toBeVisible()

  // The page that stayed open reconnected by itself, and is live again.
  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'laptop')
  await expect(row(other, /laptop/)).toBeVisible()
  await expect(row(other, /Kitchen tablet/)).toBeVisible()
})

test('a device leaving the network shows as offline live, and as online again once it asks for an address', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  const [page, other] = [await testbed.phone({ signedIn: true }), await testbed.phone({ signedIn: true })]
  await onDevices(page)
  await onDevices(other)
  await expect(row(page, /tablet/)).toContainText('Online')
  await row(other, /tablet/).click()
  const details = other.getByRole('dialog', { name: 'tablet' })
  await expect(details).toContainText('Online')

  await testbed.sim('leave', '02:00:00:00:00:01')

  await expect(row(page, /tablet/)).toContainText('Offline', { timeout: 1_000 })
  await expect(details).toContainText('Offline', { timeout: 1_000 })

  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await expect(row(page, /tablet/)).toContainText('Online', { timeout: 1_000 })
})
