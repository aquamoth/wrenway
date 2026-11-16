// The check page, the first page of first boot, at phone width: the WAN picks itself from what the
// hardware simulator reports on each port, and the page follows it live.
import { expect, test } from './testbed'

test('with no lease the check asks for the internet cable; a lease, then the internet, turn it green without a refresh', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await expect(page.getByText('No internet cable')).toBeVisible()
  await expect(page.getByText('Plug the internet cable into a free port')).toBeVisible()

  // A cable to the modem: the modem hands out an address, but its line isn't up yet.
  await testbed.sim('upstream', '2')
  await expect(page.getByText('Port 2 · No internet')).toBeVisible()
  await expect(page.getByText('The internet cable is in, but no internet comes through')).toBeVisible()

  // The modem's line comes up later; the page has nothing to wait for and turns green by itself.
  await testbed.sim('internet', '2', 'up')
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
  await expect(page.getByText(/no internet comes through/)).toBeHidden()
})

test('with leases on several ports, the first to reach the internet is the WAN without waiting for the others', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await testbed.sim('upstream', '1')
  await testbed.sim('upstream', '3')
  await expect(page.getByText('Port 1 · No internet')).toBeVisible()

  await testbed.sim('upstream', '2', '--internet')

  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
})

test('moving the cable moves the WAN, and after a restart of the core the check runs again', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await testbed.sim('upstream', '1', '--internet')
  await expect(page.getByText('Port 1 · Connected')).toBeVisible()

  await testbed.sim('unplug', '1')
  await expect(page.getByText('No internet cable')).toBeVisible()
  await testbed.sim('upstream', '2', '--internet')
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()

  // While the core is stopped, the cable goes back to port 1. The page stays open and reconnects.
  await testbed.stopCore()
  await testbed.sim('unplug', '2')
  await testbed.sim('upstream', '1', '--internet')
  await testbed.startCore()

  await expect(page.getByText('Port 1 · Connected')).toBeVisible()
})

test('the WAN row names its port, and shows its address and upstream gateway only when asked', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  await expect(page.getByText('No internet cable')).toBeVisible()
  await expect(page.getByRole('button', { name: /Internet/ }), 'nothing to ask for without a WAN').toHaveCount(0)

  await testbed.sim('upstream', '2', '--internet')
  const wan = page.getByRole('button', { name: /Internet/ })
  await expect(wan).toContainText('Port 2 · Connected')
  await expect(page.getByText('198.51.100.102')).toHaveCount(0)

  await wan.click()
  const sheet = page.getByRole('dialog', { name: 'Internet' })
  await expect(sheet.getByText('198.51.100.102', { exact: true })).toBeVisible()
  await expect(sheet.getByText('198.51.100.1', { exact: true })).toBeVisible()
})

test('until the core reaches the HAL, the check says it is checking, never that there is no cable', async ({ testbed }) => {
  await testbed.startCore()
  const page = await testbed.phone()
  await page.goto('/')
  await expect(page.getByText('Checking…')).toBeVisible()
  await expect(page.getByText('No internet cable')).toHaveCount(0)
  await expect(page.getByText('Plug the internet cable into a free port')).toHaveCount(0)

  await testbed.startSimulator()

  await expect(page.getByText('No internet cable')).toBeVisible()
  await expect(page.getByText('Checking…')).toHaveCount(0)
})

test('a restart of the core keeps the WAN when no cable moved', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()
  await page.goto('/')
  // An old router on port 1 got its lease first; the modem on port 2 reached the internet first.
  await testbed.sim('upstream', '1')
  await testbed.sim('upstream', '2', '--internet')
  await testbed.sim('internet', '1', 'up')
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()

  await testbed.restartCore()

  // The new core picks the same port again from what the simulator reports, times included.
  const wanPort = async () => ((await testbed.get('/api/v1/wans')).body as { items: { spec: { port: number } }[] }).items[0].spec.port
  await expect.poll(wanPort).toBe(2)
  await page.reload()
  await expect(page.getByText('Port 2 · Connected')).toBeVisible()
})
