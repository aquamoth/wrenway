// The Devices tab at phone width: every device, live. A device reported from the simulator's
// command line shows up in Untrusted, a rename reaches every other open client and survives a
// restart, and a device leaving the network shows as offline, with no reload; one in Untrusted is
// hidden while it is offline, and shows again, as it was, once it is back (#166).
// Above them are the router, the switches and the access points, each opening its sheet.
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

/** Opens the web UI on the Devices tab. */
async function onDevices(page: Page) {
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await expect(page.getByRole('heading', { name: 'Devices', level: 1 })).toBeVisible()
}

const row = (page: Page, name: string | RegExp) => page.getByRole('main').getByRole('button', { name })

test('a reported device shows up live in Untrusted, and a rename reaches every client and survives a restart', { tag: '@timing' }, async ({ testbed }) => {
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

test('a device leaving the network shows as offline live, and as online again once it asks for an address', { tag: '@timing' }, async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet', 'home')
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

test('a device in Untrusted is hidden while it is offline, its open sheet stays, and it shows again as it was once it is back', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await testbed.device('02:00:00:00:00:02', 'laptop', 'home')
  const [page, other] = [await testbed.phone({ signedIn: true }), await testbed.phone({ signedIn: true })]
  await onDevices(page)
  await onDevices(other)
  await row(other, /tablet/).click()
  const details = other.getByRole('dialog', { name: 'tablet' })
  await details.getByRole('textbox', { name: 'Name' }).fill('Kitchen tablet')
  await details.getByRole('textbox', { name: 'Name' }).press('Enter')
  await expect(row(page, /Kitchen tablet/)).toContainText('Untrusted')

  await testbed.sim('leave', '02:00:00:00:00:01')
  await testbed.sim('leave', '02:00:00:00:00:02')

  await expect(row(page, /Kitchen tablet/)).toHaveCount(0)
  await expect(row(page, /laptop/), 'in Home, so it stays').toContainText('Offline')
  // The sheet open on it stays, and says it is offline.
  await expect(details).toContainText('Offline')
  await other.keyboard.press('Escape')
  await expect(row(other, /Kitchen tablet/)).toHaveCount(0)

  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await expect(row(page, /Kitchen tablet/)).toContainText('Online')
  await expect(row(page, /Kitchen tablet/)).toContainText('Untrusted')
})

test('the router, the switches and the access points are above the devices, each opening its sheet, and the internet port is changed from the router’s', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('snmp', 'switch', '127.0.3.10', '02:00:00:00:00:21', '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '2')
  const page = await testbed.phone({ signedIn: true })
  await onDevices(page)

  const rows = page.getByRole('region', { name: 'Infrastructure' }).getByRole('button')
  await expect(rows).toHaveText([/^Router\s*Online/, /^hall-switch\s*Not trusted yet/])
  await rows.nth(1).click()
  const hall = page.getByRole('dialog', { name: 'hall-switch' })
  await hall.getByRole('button', { name: 'Trust' }).click()
  await expect(rows.nth(1)).toContainText('Online')
  await page.keyboard.press('Escape')

  // The modem is moved from port 1 to port 3.
  await testbed.sim('unplug', '1')
  await rows.first().click()
  const router = page.getByRole('dialog', { name: 'Router' })
  await router.getByRole('button', { name: 'Internet Port 1 · No internet cable' }).click()
  const internet = page.getByRole('dialog', { name: 'Internet' })
  await internet.getByRole('checkbox', { name: 'Port 3' }).click()
  await expect(internet.getByRole('checkbox', { name: 'Port 3' })).toBeChecked()
  await expect(internet.getByRole('checkbox', { name: 'Port 1' })).not.toBeChecked()
  await testbed.sim('upstream', '3', '--internet')
  await expect(internet.getByText('Port 3 · Connected')).toBeVisible()
})
