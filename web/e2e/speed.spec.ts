// The speed tests (#417), at phone width: of the internet from the Home tab's card, and of what is at
// home. The simulator measures what `wrenway-sim speed-test` says, each phase over about two seconds.
import { expect, test } from './testbed'

const ROUTER = '02:00:00:00:00:42'
const SWITCH = '02:00:00:00:00:21'
const MEASURED = { timeout: 15_000 }

test('the internet is measured from the Home tab, shows how it goes and what it measured, and is stopped', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('speed', '1', '1000')
  await testbed.sim('speed-test', 'internet', '480', '95', '--delay', '12')
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  const card = page.getByRole('button', { name: /^Speed/ })
  await expect(card).toContainText('Not measured yet.')

  await card.click()
  const sheet = page.getByRole('dialog', { name: 'Speed', exact: true })
  const internet = sheet.getByRole('region', { name: 'Internet' })
  await expect(internet).toContainText('speed.cloudflare.com sees your public address.')
  await expect(internet).toContainText('Port 1 Gbit/s')
  await expect(sheet.getByRole('region', { name: 'At home' })).toHaveCount(0)
  await internet.getByRole('button', { name: 'Test' }).click()
  await expect(internet.getByRole('status')).toHaveText('Measuring the download…', MEASURED)
  await expect(internet.getByRole('status')).toHaveText(/\d:\d\d/, MEASURED)
  const figure = (label: string) => internet.locator('dl > div').filter({ hasText: label })
  await expect(figure('Download')).toHaveText('Download480Mbit/s')
  await expect(figure('Upload')).toHaveText('Upload95Mbit/s')
  await expect(figure('Delay')).toHaveText('Delay12ms')

  // Stopped, the last result stands.
  await testbed.sim('speed-test', 'internet', '10', '10')
  await internet.getByRole('button', { name: 'Test' }).click()
  await expect(internet.getByRole('status')).toHaveText('Measuring the download…', MEASURED)
  await internet.getByRole('button', { name: 'Stop' }).click()
  await expect(internet.getByRole('button', { name: 'Test' })).toBeVisible()
  await expect(figure('Download')).toHaveText('Download480Mbit/s')

  // One that fails says why.
  await testbed.sim('speed-test', 'internet', '--fails', 'busy: the test server takes no more tests for 57 minutes')
  await internet.getByRole('button', { name: 'Test' }).click()
  await expect(internet.getByRole('status')).toHaveText('The test server takes no more tests for 57 minutes.', MEASURED)
})

test('at home the slow one stands out, and one that can’t be measured says so with its port’s speed', async ({ testbed }) => {
  test.setTimeout(90_000)
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('openwrt', ROUTER, '--port', '2', '--wifi-router')
  await testbed.sim('speed', '2', '1000')
  await testbed.sim('snmp', 'switch', '127.0.3.10', SWITCH, '--name', 'hall-switch', '--model', 'Example GS-8', '--port', '3')
  await testbed.sim('speed', '3', '1000')
  await testbed.sim('speed-test', ROUTER, '310', '290')
  await testbed.activate()
  await testbed.trust('hall-switch')
  const id = await testbed.trust('Router 00:42')
  await expect.poll(async () => (await testbed.request('POST', `/api/v1/infrastructure/${id}/adopt`, {})).status, MEASURED).toBe(202)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('button', { name: /^Speed/ }).click()
  const home = page.getByRole('dialog', { name: 'Speed', exact: true }).getByRole('region', { name: 'At home' })
  const row = (name: string) => home.getByRole('button', { name })
  await expect(row('hall-switch')).toContainText("This model can't be measured.Port 1 Gbit/s")
  await expect(row('Router 00:42')).toContainText('Not measured yet.', { timeout: 60_000 })

  await home.getByRole('button', { name: 'Test', exact: true }).click()
  await expect(row('Router 00:42')).toContainText(/Download · \d+ Mbit\/s/, MEASURED)
  await expect(row('Router 00:42')).toContainText('310 down · 290 up Mbit/s', MEASURED)

  // Its own sheet has it too, and tests it alone.
  await row('Router 00:42').click()
  const speed = page.getByRole('dialog', { name: 'Router 00:42' }).getByRole('region', { name: 'Speed' })
  await expect(speed.getByRole('status')).toHaveText(/^Slow for its port · /)
  await testbed.sim('speed-test', ROUTER, '941', '938')
  await speed.getByRole('button', { name: 'Test' }).click()
  await expect(speed.locator('dl > div').first()).toHaveText('Download941Mbit/s', MEASURED)
  await expect(speed.getByRole('status')).not.toHaveText(/Slow/, MEASURED)
})
