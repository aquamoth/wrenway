// The walking skeleton at phone width: a device reported from the simulator's command line shows
// up live, and a rename reaches every other open client and survives a restart of the core. The
// appliance is activated, so signed-in phones open on the daily view, which lands on the Devices
// page until the daily view has its four tabs.
import { expect, test } from './testbed'

test('a reported device shows up live, and a rename reaches every client and survives a restart', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const [page, other] = [await testbed.phone({ signedIn: true }), await testbed.phone({ signedIn: true })]
  for (const p of [page, other]) {
    await p.goto('/')
    await expect(p.getByText('No devices yet.')).toBeVisible()
  }

  // Report: a device asks for an address. Appear: it shows up on both pages, with no reload.
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  for (const p of [page, other]) {
    await expect(p.getByRole('button', { name: /tablet/ })).toContainText('Untrusted')
  }

  // Rename it in place on one page.
  await page.getByRole('button', { name: /tablet/ }).click()
  const name = page.getByRole('textbox', { name: 'Name' })
  await expect(name).toHaveValue('tablet')
  await name.fill('Kitchen tablet')
  await name.press('Enter')

  // The other page has it within a second.
  await expect(other.getByRole('button', { name: /Kitchen tablet/ })).toBeVisible({ timeout: 1_000 })

  // After a restart of the core, a fresh load still has the new name, from the store, over the
  // same certificate (the browser pinned it, so a new one would fail).
  await testbed.restartCore()
  await page.reload()
  await expect(page.getByRole('button', { name: /Kitchen tablet/ })).toBeVisible()

  // The page that stayed open reconnected by itself, and is live again.
  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'laptop')
  await expect(other.getByRole('button', { name: /laptop/ })).toBeVisible()
  await expect(other.getByRole('button', { name: /Kitchen tablet/ })).toBeVisible()
})
