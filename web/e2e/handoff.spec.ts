// A page that follows its device to the router's address in its new subnet (#195): it arrives there
// with a one-time sign-in handed over in its address's fragment, and, with no session at that
// address, is signed in by it, at phone width. The fragment leaves the address at once. Used again,
// the sign-in page says the router's address changed. (The simulator's devices are on the
// computer's loopback, and the router has no address in another subnet there, so the page that hands
// the sign-in over is a browser on the same device, as the core tells it by its address.)
import type { Page } from '@playwright/test'
import { expect, test } from './testbed'

const TABLET = '02:00:00:00:00:01'

/** A sign-in to hand over, asked for by `page`'s own scripts, as the web UI asks. */
async function handOff(page: Page): Promise<string> {
  return page.evaluate(async () => {
    const response = await fetch('/api/v1/accounts/root/handoffs', { method: 'POST', headers: { 'Wrenway-Anti-Forgery': '1' } })
    return ((await response.json()) as { token: string }).token
  })
}

test('a page that arrives with a sign-in handed over is signed in, once, and the token leaves its address', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.device(TABLET, 'tablet', 'home')
  const before = await testbed.phone({ signedIn: true, device: TABLET })
  await before.goto('/')
  const token = await handOff(before)

  const after = await testbed.phone({ device: TABLET })
  await after.goto(`/#handoff=${token}`)

  await expect(after.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  expect(new URL(after.url()).hash).toBe('')

  const again = await testbed.phone({ device: TABLET })
  await again.goto(`/#handoff=${token}`)
  await expect(again.getByRole('heading', { name: 'Sign in' })).toBeVisible()
  await expect(again.getByText("The router's address changed. Type the admin password to sign in again.")).toBeVisible()
})
