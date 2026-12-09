// The core and the simulator over loopback TCP, as on Windows, where it is the default: the walking
// skeleton (a device reported from the simulator's command line shows up, is renamed, and keeps its
// name across a restart of the core), a restarted simulator that the core reaches again on the same
// port, and a device's browser that the core tells by its address. Every other spec runs over the
// platform's default, which is the Unix socket on Linux.
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

test.use({ transport: 'tcp' })

const row = (page: Page, name: string | RegExp) => page.getByRole('main').getByRole('button', { name })

async function onDevices(page: Page) {
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await expect(page.getByRole('heading', { name: 'Devices', level: 1 })).toBeVisible()
}

test('over loopback TCP a reported device shows up, keeps its new name across a restart, and the core reaches a restarted simulator', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await onDevices(page)

  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await expect(row(page, /tablet/)).toContainText('Untrusted')
  await row(page, /tablet/).click()
  const name = page.getByRole('dialog').getByRole('textbox', { name: 'Name' })
  await name.fill('Kitchen tablet')
  await name.press('Enter')
  await page.keyboard.press('Escape')
  // Saved before the core restarts: the list has the new name only once the core has it.
  await expect(row(page, /Kitchen tablet/)).toBeVisible()

  await testbed.restartCore()
  await page.reload()
  await expect(row(page, /Kitchen tablet/)).toBeVisible()

  // A fresh simulator on the same ports: the core connects to it again by itself, and hears it.
  await testbed.restartSimulator()
  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'laptop')
  await expect(row(page, /laptop/)).toBeVisible()
})

test('over loopback TCP a browser on a device is told apart by its address', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device('02:00:00:00:00:01', 'tablet')

  const tablet = await testbed.phone({ signedIn: true, device: '02:00:00:00:00:01' })
  await onDevices(tablet)

  await expect(row(tablet, /tablet/)).toContainText('this device')
})
