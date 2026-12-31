// The internet port is never part of the home network once the router is activated (#488), at phone
// width. Ready asks for the port while the router has found none, before Activate, and a router
// activated without one serves only the ports its owner is on until the owner chooses it on Home.
import type { Page } from '@playwright/test'
import { PASSWORD, expect, test, type Testbed } from './testbed'

const PHONE = '02:00:00:00:00:01'
const STRANGER = '02:00:00:00:00:02'

const ports = (page: Page) => page.getByRole('group', { name: 'Choose the port for the internet cable.' })
const port = (page: Page, number: number) => ports(page).getByRole('checkbox', { name: `Port ${number}` })
const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })

/** The ports whose devices the router serves, and its internet port, as the simulator was handed them. */
async function served(testbed: Testbed) {
  const { dhcp, networks } = JSON.parse(await testbed.sim('show'))
  return { ports: dhcp.ports, internet: networks.wan }
}

/** Goes through setup, as far as Ready, on a router with no internet. */
async function toReady(page: Page) {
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
}

test('Ready asks for the internet port when the router found none, and the modem that comes up there later is the internet', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--port', '2')
  const page = await testbed.phone({ device: PHONE })
  await toReady(page)

  await expect(ports(page)).toBeVisible()
  // Without one, it asks first.
  await button(page, 'Activate').click()
  const asked = page.getByRole('alertdialog', { name: 'Activate without internet?' })
  await expect(asked).toContainText('Nothing at home reaches the internet until you choose a port or Mobile.')
  await page.screenshot({ path: test.info().outputPath('asked.png'), animations: 'disabled' })
  await asked.getByRole('button', { name: 'Cancel' }).click()
  await page.screenshot({ path: test.info().outputPath('ready.png') })
  // Not the port the phone is on.
  await port(page, 2).click()
  await expect(page.getByRole('alert')).toHaveText('You are connected through port 2. Pick another port.')
  await port(page, 1).click()
  await expect(port(page, 1)).toBeChecked()
  await button(page, 'Activate').click()

  await expect(page.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  await expect(ports(page)).toHaveCount(0)
  await expect.poll(() => served(testbed)).toEqual({ ports: [2, 3, 4], internet: 1 })
  // The provider answers at last: nothing more is asked of the owner.
  await testbed.signIn()
  await testbed.sim('upstream', '1', '--internet')
  await expect.poll(async () => ((await testbed.get('/api/v1/wans/1')).body as { status: { internet: boolean } }).status.internet).toBe(true)
  expect(await served(testbed)).toEqual({ ports: [2, 3, 4], internet: 1 })
})

test('a home that is to have no internet is activated without a port, once confirmed, and every port is its own', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--port', '2')
  const page = await testbed.phone({ device: PHONE })
  await toReady(page)
  await button(page, 'Activate').click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Activate' }).click()

  await expect(page.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  await expect(ports(page), 'nothing is asked for any more').toHaveCount(0)
  await expect.poll(() => served(testbed)).toEqual({ ports: [1, 2, 3, 4], internet: null })
})

test('a router activated with no internet port serves only its owner’s port, until the owner chooses the port on Home', async ({ testbed }) => {
  await testbed.start()
  await testbed.sim('lease', PHONE, '--hostname', 'phone', '--port', '2')
  await testbed.sim('lease', STRANGER, '--hostname', 'stranger', '--port', '1')
  const page = await testbed.phone({ device: PHONE })
  await testbed.savePassword()
  // As a release from before this did from the Ready page.
  expect((await testbed.request('POST', '/api/v1/setup/activate', {})).status).toBe(201)
  await page.goto('/')
  await page.getByLabel('Admin password').fill(PASSWORD)
  await button(page, 'Sign in').click()

  await expect(ports(page)).toBeVisible()
  await expect.poll(() => served(testbed)).toEqual({ ports: [2], internet: null })
  await page.screenshot({ path: test.info().outputPath('home.png') })
  // The provider answers: still not served, and not the internet port by itself either.
  await testbed.sim('upstream', '1', '--internet')
  await expect.poll(async () => ((await testbed.get('/api/v1/wans/1')).body as { status: { other_routers: number[] } }).status.other_routers).toEqual([1])
  expect(await served(testbed)).toEqual({ ports: [2], internet: null })

  await port(page, 1).click()

  await expect(ports(page)).toHaveCount(0)
  await expect.poll(() => served(testbed)).toEqual({ ports: [2, 3, 4], internet: 1 })
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status, 'the page confirms it').toBe(404)
  expect(await served(testbed)).toEqual({ ports: [2, 3, 4], internet: 1 })
})
