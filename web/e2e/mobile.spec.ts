// Mobile internet from a phone on the router's USB (#507), at phone width: the home goes over it while
// the internet cable has no internet, and is a home's only internet where there is no cable. The
// simulator's phone is `wrenway-sim phone`.
import type { Page } from '@playwright/test'
import { PASSWORD, expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'
/** Orange, as what needs attention is drawn, and the Internet's blue (`ATTENTION`, `BLUE` in src/pages/network/shapes.ts). */
const [ORANGE, BLUE] = ['#f97316', '#3b82f6']
/** The core counts every 10 seconds. */
const COUNTED = { timeout: 30_000 }

const button = (page: Page, name: string | RegExp) => page.getByRole('button', { name, exact: true })
const tab = (page: Page, name: string) => page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name })
const map = (page: Page) => page.getByRole('list', { name: 'Network' })
const onMap = (page: Page, name: string) => map(page).getByRole('button', { name, exact: true })
const lines = (page: Page, colour: string) => page.locator(`svg line[stroke="${colour}"]`)
const card = (page: Page) => page.getByRole('button', { name: /The internet is down/ })
const modem = (page: Page) => page.getByRole('radio', { name: 'Use a 4G modem' })

/** The line the home's internet goes over, as the simulator was handed it, and the ports it serves. */
async function served(testbed: Testbed) {
  const { dhcp, networks } = JSON.parse(await testbed.sim('show'))
  return { ports: dhcp.ports, internet: networks.wan }
}

test('while the internet is down the home goes over a phone, which the map shows and says what to do on', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  await testbed.sim('phone', 'Pixel 7a')
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(tab(page, 'Network')).toBeVisible()
  await expect(card(page)).toHaveCount(0)

  // Plugged in to charge: there, and no problem.
  await tab(page, 'Network').click()
  await expect(onMap(page, 'Pixel 7a Not sharing')).toBeVisible()
  await expect(lines(page, ORANGE)).toHaveCount(0)

  await testbed.sim('internet', '1', 'down')
  await expect(lines(page, ORANGE), 'the internet’s and the phone’s').toHaveCount(2)
  await onMap(page, 'Pixel 7a Not sharing').click()
  const phone = page.getByRole('dialog', { name: 'Pixel 7a' })
  await expect(phone.getByRole('alert')).toHaveText('Turn on USB tethering on Pixel 7a')
  await page.screenshot({ path: test.info().outputPath('not-sharing.png') })

  // Its internet is shared: used at once, with nothing to do here.
  await testbed.sim('phone', 'Pixel 7a', '--shares')
  await expect(phone).toContainText('In use')
  await expect(phone.getByRole('alert')).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(onMap(page, 'Pixel 7a In use')).toBeVisible()
  await expect(lines(page, BLUE)).toHaveCount(1)
  await expect(lines(page, ORANGE), 'the internet’s').toHaveCount(1)
  await page.screenshot({ path: test.info().outputPath('map.png') })
  await expect.poll(() => served(testbed)).toEqual({ ports: [2, 3, 4], internet: 101 })

  await onMap(page, 'Internet').click()
  const internet = page.getByRole('dialog', { name: 'Internet' })
  await expect(internet).toContainText('Pixel 7a · Connected')
  await expect(internet.getByRole('alert')).toHaveText('The internet is downUsing Pixel 7a until it is back')
  await page.screenshot({ path: test.info().outputPath('internet.png') })
  await internet.getByLabel('Move open connections back').selectOption('After 5 minutes')
  await testbed.signIn()
  await expect.poll(async () => ((await testbed.get('/api/v1/wans/1')).body as { spec: object }).spec).toMatchObject({ port: 1, mobile: false, end_mobile_after: 'five_minutes' })
  await page.keyboard.press('Escape')
  await tab(page, 'Home').click()
  await expect(card(page)).toContainText('Using Pixel 7a until it is back')
  await page.screenshot({ path: test.info().outputPath('home.png') })

  await testbed.sim('phone', 'Pixel 7a', '--shares', '--no-internet')
  await expect(card(page)).toContainText('Check the mobile data on Pixel 7a')

  await testbed.sim('internet', '1', 'up')
  await expect(card(page)).toHaveCount(0)
  await expect.poll(async () => (await served(testbed)).internet).toBe(1)
  await testbed.sim('phone', 'Pixel 7a', '--unplug')
  await tab(page, 'Network').click()
  await expect(onMap(page, 'Internet')).toBeVisible()
  await expect(map(page).getByRole('button', { name: /^Pixel 7a/ })).toHaveCount(0)
})

test('a home with no internet cable is set up on a phone, and every port is its own', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', TABLET, '--hostname', 'tablet', '--port', '2')
  await testbed.sim('phone', 'Pixel 7a')
  const page = await testbed.phone({ device: TABLET })
  await page.goto('/')
  await button(page, 'Set up').click()
  await expect(page.getByText('Turn on USB tethering on Pixel 7a')).toBeVisible()
  await testbed.sim('phone', 'Pixel 7a', '--shares')
  await expect(page.getByText('Pixel 7a · Connected')).toBeVisible()
  await button(page, 'Next').click()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await expect(onMap(page, 'Pixel 7a In use')).toBeVisible()
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Ready' })).toBeVisible()
  await button(page, 'Activate').click()

  await expect(tab(page, 'Home')).toBeVisible()
  await expect(card(page)).toHaveCount(0)
  await expect.poll(() => served(testbed)).toEqual({ ports: [1, 2, 3, 4], internet: 101 })
  await tab(page, 'Network').click()
  await onMap(page, 'Internet').click()
  await expect(modem(page)).toBeChecked()

  await page.keyboard.press('Escape')
  await testbed.sim('phone', 'Pixel 7a', '--unplug')
  await tab(page, 'Home').click()
  await expect(card(page)).toContainText('Plug in the 4G modem')
})

test('Ready offers a 4G modem beside the ports, before one is plugged in', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', TABLET, '--hostname', 'tablet', '--port', '2')
  const page = await testbed.phone({ device: TABLET })
  await page.goto('/')
  await button(page, 'Set up').click()
  await button(page, 'Continue without internet').click()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your network' })).toBeVisible()
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  await button(page, 'Next').click()
  await expect(page.getByRole('heading', { name: 'Ready' })).toBeVisible()
  await expect(button(page, 'Activate')).toBeDisabled()
  await modem(page).click()
  await expect(modem(page)).toBeChecked()
  await page.screenshot({ path: test.info().outputPath('ready.png') })
  await button(page, 'Activate').click()
  await expect(tab(page, 'Home')).toBeVisible()
  await expect.poll(() => served(testbed)).toEqual({ ports: [1, 2, 3, 4], internet: null })
})

test('the traffic of the internet cable and of the phone are counted apart', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.sim('port-traffic', '1', '800000000', '80000000')
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await button(page, /^Traffic/).click()
  const connections = page.getByLabel('Internet connections')
  await expect(page.getByRole('dialog', { name: 'Traffic' })).toBeVisible()
  await expect(connections, 'no phone was used yet').toHaveCount(0)

  await testbed.sim('internet', '1', 'down')
  await testbed.sim('phone', 'Pixel 7a', '--shares', '--receives', '80000000', '--sends', '8000000')
  await expect(connections.getByText('Pixel 7a')).toBeVisible(COUNTED)
  await expect(connections.locator('div').filter({ hasText: 'Pixel 7a' })).toHaveText(/^Pixel 7a[\d.]+ MB$/)
  await expect(connections.locator('div').filter({ hasText: 'Internet cable' })).toHaveText(/^Internet cable[\d.]+ [MG]B$/)
  await connections.scrollIntoViewIfNeeded()
  await page.screenshot({ path: test.info().outputPath('traffic.png') })
  await page.keyboard.press('Escape')

  await tab(page, 'Network').click()
  await onMap(page, 'Pixel 7a In use').click()
  const phone = page.getByRole('dialog', { name: 'Pixel 7a' })
  await expect(phone.getByText('so far')).toHaveText(/^[\d.]+ MB so far$/, COUNTED)
  await page.screenshot({ path: test.info().outputPath('phone.png') })
})
