// How a browser reaches the web UI: over plain HTTP by the doorway (the way into setup before
// Activate, the way in to manage the router after), or over HTTPS directly. The doorway sends a
// browser on by the appliance's name it came by (`router.local`, `wrenway.local`, `wrenway.home.arpa`),
// and as `router.home.arpa`, the name the box's own DNS answers on every system, otherwise (#202, #317).
// The browser trusts the core's certificate by its pinned key, as every test's browser does.
import { expect, PASSWORD, test } from './testbed'

test('any plain-HTTP address is redirected to the doorway, which warns about the certificate, then Continue opens the web UI over HTTPS', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()

  // A captive portal probe, say: some other host, some other path, redirected to the appliance.
  await page.goto(`http://connectivitycheck.example.com:${testbed.httpPort}/generate_204`)
  await expect(page).toHaveURL(`http://router.home.arpa:${testbed.httpPort}/`)
  await expect(page.getByRole('heading', { name: 'Set up your router' })).toBeVisible()
  await expect(page.getByText("On the next page your browser warns that the router's certificate isn't trusted.")).toBeVisible()

  await page.getByRole('link', { name: 'Continue' }).click()

  await expect(page).toHaveURL(`https://router.home.arpa:${testbed.httpsPort}/`)
  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
})

test('once activated, the doorway opens the router, warns about the certificate only in case, and Open opens the web UI over HTTPS by the name it came by', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })

  await page.goto(`http://router.local:${testbed.httpPort}/`)
  await expect(page.getByRole('heading', { name: 'Open your router' })).toBeVisible()
  await expect(page.getByText("If your browser warns about the router's certificate, accept it to continue.")).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Set up your router' })).toHaveCount(0)

  await page.getByRole('link', { name: 'Open' }).click()

  await expect(page).toHaveURL(`${testbed.url}/`)
  await expect(page.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
})

test('a browser that came by a wrenway name stays on it', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()

  for (const name of ['wrenway.local', 'wrenway.home.arpa']) {
    await page.goto(`http://${name}:${testbed.httpPort}/`)
    await page.getByRole('link', { name: 'Continue' }).click()

    await expect(page).toHaveURL(`https://${name}:${testbed.httpsPort}/`)
    await expect(page.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
  }
})

test('at router.home.arpa the router is managed as at router.local, with a session of its own', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })

  await page.goto(`http://router.home.arpa:${testbed.httpPort}/`)
  await page.getByRole('link', { name: 'Open' }).click()

  // The session the phone has is router.local's: a cookie belongs to the name it was set at.
  await expect(page).toHaveURL(`https://router.home.arpa:${testbed.httpsPort}/`)
  await expect(page.getByRole('heading', { name: 'Sign in' })).toBeVisible()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await page.getByRole('button', { name: 'Sign in' }).click()
  await expect(page.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  // Live, as at the other name: a device that joins shows without a reload.
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Devices' }).click()
  await expect(page.getByRole('heading', { name: 'Devices', level: 1 })).toBeVisible()
  await testbed.sim('lease', '02:00:00:00:00:01', '--hostname', 'tablet')
  await expect(page.getByRole('main').getByRole('button', { name: /tablet/ })).toBeVisible()
})

test('a browser that arrives over HTTPS goes straight to the web UI, never the doorway', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()

  await page.goto('/')

  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway' })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Set up your router' })).toHaveCount(0)
})
