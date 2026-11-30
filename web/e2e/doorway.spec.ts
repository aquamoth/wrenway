// How a browser reaches the web UI: over plain HTTP by the doorway, or over HTTPS directly. The
// browser trusts the core's certificate by its pinned key, as every test's browser does.
import { expect, test } from './testbed'

test('any plain-HTTP address lands on the doorway, which warns about the certificate, then Continue opens the web UI over HTTPS', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()

  // A captive portal probe, say: some other host, some other path.
  await page.goto(`http://connectivitycheck.example.com:${testbed.httpPort}/generate_204`)
  await expect(page.getByRole('heading', { name: 'Set up your router' })).toBeVisible()
  await expect(page.getByText("On the next page your browser warns that the router's certificate isn't trusted.")).toBeVisible()

  await page.getByRole('link', { name: 'Continue' }).click()

  await expect(page).toHaveURL(`${testbed.url}/`)
  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
})

test('a browser that arrives over HTTPS goes straight to the web UI, never the doorway', async ({ testbed }) => {
  await testbed.start()
  const page = await testbed.phone()

  await page.goto('/')

  await expect(page.getByRole('heading', { name: 'Checking your router' })).toBeVisible()
  await expect(page.getByRole('heading', { name: 'Set up your router' })).toHaveCount(0)
})
