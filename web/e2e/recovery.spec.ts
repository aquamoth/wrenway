// The recovery at phone width: one device alone with the router soon after it started regains access
// from the sign-in page, before any session (docs/design/first-boot.md: Regaining access). Signing in
// on it makes it trusted, in Home, keeping everything; Factory reset, the last resort for a forgotten
// password, leads to a page that says what is lost and erases everything without the password. Both
// are offered only while the device is alone: a second device closes the recovery.
//
// The simulated box hears every device that asks for an address; `wrenway-sim clock --since-boot`
// makes the minute of listening pass, or the ten minutes since boot.
//
// A box with one port, whose port is the internet and whose LAN is its own Wi-Fi, has no recovery
// (#486): started with nothing in its port, it serves the household Wi-Fi, and admits nobody on it.
// `wrenway-sim speed 1 --can 1000` is the port telling it has no link, and `wrenway-sim join` the
// phone on the box's own Wi-Fi.
import fs from 'node:fs'
import path from 'node:path'
import type { Page } from '@playwright/test'
import { expect, PASSWORD, test, type Testbed } from './testbed'

const LAPTOP = '02:00:00:00:00:01'

type Group = { id: string; devices: string[]; management: boolean; internet: boolean }

/** The access groups the core last handed the simulated box. */
async function groups(testbed: Testbed): Promise<Group[]> {
  return JSON.parse(await testbed.sim('show')).reachability.groups as Group[]
}

/**
 * An activated router with the laptop in Untrusted, which the box has heard alone on its ports for two
 * minutes since it started: the recovery is open to it, and it reaches the management.
 */
async function laptopAlone(testbed: Testbed): Promise<string> {
  // The box booted just now: the simulated one is an hour old unless told.
  await testbed.startSimulator(['--since-boot', '0s'])
  await testbed.startCore()
  await testbed.activate()
  const id = await testbed.device(LAPTOP, 'laptop')
  await testbed.sim('clock', '--since-boot', '2m')
  await expect.poll(async () => (await groups(testbed)).find((g) => g.id === 'recovery')?.devices).toEqual([LAPTOP])
  return id
}

/** The sign-in page on the laptop, which has no session. */
async function signInOnTheLaptop(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ device: LAPTOP })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Sign in', level: 1 })).toBeVisible()
  return page
}

async function screenshot(page: Page, name: string) {
  await page.screenshot({ path: test.info().outputPath(`${name}.png`) })
}

test('signing in on the device alone with the router makes it trusted in Home, and History says so', async ({ testbed }) => {
  const id = await laptopAlone(testbed)
  const recovery = (await groups(testbed)).find((g) => g.id === 'recovery')!
  expect([recovery.management, recovery.internet], 'the management, and nothing more').toEqual([true, false])
  const page = await signInOnTheLaptop(testbed)

  await expect(page.getByRole('button', { name: 'Factory reset' })).toBeVisible()
  const signIn = page.getByRole('button', { name: /^Sign in and trust this device/ })
  await expect(page.getByRole('button', { name: /^Sign in/ })).toHaveText('Sign in · needs the password')
  await page.getByLabel('Admin password').fill(PASSWORD)
  await expect(signIn).toBeEnabled()
  await screenshot(page, 'sign-in-alone')
  await signIn.click()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  const device = (await testbed.get(`/api/v1/devices/${id}`)).body as { spec: { group: string } }
  expect(device.spec.group).toBe('home')
  const revisions = ((await testbed.get('/api/v1/revisions')).body as { items: { status: { summary: string } }[] }).items
  expect(revisions[0].status.summary).toBe('Moved device "laptop" to Home, signing in on it alone with the router')
  await expect.poll(async () => (await groups(testbed)).find((g) => g.id === 'home')?.devices).toEqual([LAPTOP])
  expect((await groups(testbed)).find((g) => g.id === 'recovery'), 'Home has the management now').toBeUndefined()
})

test('a second device on the network, or the ten minutes since the router started, close the recovery', async ({ testbed }) => {
  await laptopAlone(testbed)
  const page = await signInOnTheLaptop(testbed)
  const reset = page.getByRole('button', { name: 'Factory reset' })
  await expect(reset).toBeVisible()
  const elsewhere = await testbed.phone()
  await elsewhere.goto('/')
  await expect(elsewhere.getByRole('button', { name: /^Sign in/ })).toHaveText('Sign in · needs the password')
  await expect(elsewhere.getByRole('button', { name: 'Factory reset' }), 'a browser on no device the router can tell').toHaveCount(0)

  await testbed.sim('lease', '02:00:00:00:00:02', '--hostname', 'phone')

  await expect(reset).toHaveCount(0)
  await expect(page.getByRole('button', { name: /^Sign in/ })).toHaveText('Sign in · needs the password')
  await expect.poll(async () => (await groups(testbed)).find((g) => g.id === 'recovery')).toBeUndefined()
  // The other device leaves, but it was heard: the recovery stays closed until the router starts again.
  await testbed.sim('leave', '02:00:00:00:00:02')
  await page.waitForTimeout(4_000)
  await expect(reset).toHaveCount(0)
})

test('ten minutes after the router started, the recovery is closed', async ({ testbed }) => {
  await laptopAlone(testbed)
  const page = await signInOnTheLaptop(testbed)
  await expect(page.getByRole('button', { name: 'Factory reset' })).toBeVisible()

  await testbed.sim('clock', '--since-boot', '10m')

  await expect(page.getByRole('button', { name: 'Factory reset' })).toHaveCount(0)
  await expect.poll(async () => (await groups(testbed)).find((g) => g.id === 'recovery')).toBeUndefined()
})

test('the factory reset without the password explains the danger, erases everything and powers the box off', async ({ testbed }) => {
  await laptopAlone(testbed)
  const certificate = testbed.certificate()
  const page = await signInOnTheLaptop(testbed)

  await page.getByRole('button', { name: 'Factory reset' }).click()
  await expect(page.getByRole('heading', { name: 'Factory reset', level: 1 })).toBeVisible()
  await expect(page.getByText('Only for a forgotten admin password. If you still know it, go back and sign in: that keeps everything.')).toBeVisible()
  await expect(page.getByRole('region', { name: 'What is lost' })).toContainText('every device, access group and schedule, and all of History')
  await screenshot(page, 'factory-reset-alone')
  await page.getByRole('button', { name: 'Back' }).click()
  await expect(page.getByRole('heading', { name: 'Sign in', level: 1 })).toBeVisible()
  await page.getByRole('button', { name: 'Factory reset' }).click()
  await page.getByRole('button', { name: 'Erase and shut down' }).click()

  await expect(page.getByText('The router is erasing everything, and then it shuts down.')).toBeVisible()
  await screenshot(page, 'shutting-down')
  expect(await testbed.simulatorStopped(), 'the box powered off').toBe(0)
  expect(await testbed.coreStopped(), 'the core stopped with it').toBe(0)
  const left = (name: string) => fs.existsSync(path.join(path.dirname(testbed.db), name))
  expect(['store.sqlite', 'certificate.pem', 'private-key.pem', 'factory-reset'].filter(left), 'the core erased its files').toEqual([])

  // The box is turned on again.
  await testbed.start()
  const setup = (await testbed.get('/api/v1/setup')).body as { status: { activated: boolean } }
  expect(setup.status.activated, 'first boot').toBe(false)
  expect(((await testbed.get('/api/v1/accounts')).body as { items: unknown[] }).items, 'no admin password').toEqual([])
  expect(testbed.certificate(), 'a new certificate').not.toEqual(certificate)
})

// ---- a box with one port ----

const PHONE = '02:00:00:00:00:05'
/** A bare board: one port, and a radio that serves one network at a time. */
const ONE_PORT = ['--ports', '1', '--radio', 'one-network']

/** The Wi-Fi the core last handed the simulated box's own radio: the household's by its name, or null for the setup Wi-Fi. */
async function wifiOnTheRadio(testbed: Testbed): Promise<string | null | undefined> {
  return (JSON.parse(await testbed.sim('show')).wifi as { name: string | null } | null)?.name
}

test('a box with one port started with nothing in it serves the household Wi-Fi, and offers a phone alone on it nothing but signing in', async ({ testbed }) => {
  await testbed.startSimulator(ONE_PORT)
  await testbed.startCore()
  await testbed.sim('speed', '1', '1000', '--can', '1000')
  await testbed.sim('upstream', '1', '--internet')
  await expect.poll(async () => ((await testbed.get('/api/v1/wans/1')).body as { spec: { port: number | null } }).spec.port).toBe(1)
  const household = ((await testbed.get('/api/v1/wifi')).body as { spec: { name: string } }).spec.name
  await testbed.activate()
  await expect.poll(() => wifiOnTheRadio(testbed)).toBe(household)

  // The internet cable is pulled, and the box turned off and on.
  await testbed.restartSimulator([...ONE_PORT, '--since-boot', '0s'])
  await testbed.sim('speed', '1', '--can', '1000')
  await expect.poll(() => wifiOnTheRadio(testbed)).toBe(household)
  await testbed.sim('join', PHONE)
  const id = await testbed.device(PHONE, 'phone')
  await testbed.sim('clock', '--since-boot', '2m')

  const page = await testbed.phone({ device: PHONE })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Sign in', level: 1 })).toBeVisible()
  // The page has asked whether the recovery is open more than once.
  await page.waitForTimeout(4_000)
  await expect(page.getByRole('button', { name: 'Restore a configuration' })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Factory reset' })).toHaveCount(0)
  expect((await groups(testbed)).find((g) => g.id === 'recovery')).toBeUndefined()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await screenshot(page, 'sign-in-alone-on-the-household-wifi')
  await page.getByRole('button', { name: 'Sign in', exact: true }).click()

  await expect(page.getByRole('heading', { name: 'Home', level: 1 })).toBeVisible()
  const device = (await testbed.get(`/api/v1/devices/${id}`)).body as { spec: { group: string } }
  expect(device.spec.group, 'signing in moved it nowhere').toBe('untrusted')
  expect(await wifiOnTheRadio(testbed), 'never the setup Wi-Fi').toBe(household)
})
