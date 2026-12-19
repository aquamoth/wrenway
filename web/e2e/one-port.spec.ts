// First boot on a box with one port and a radio that serves one network at a time (#278), as a bare
// board is, at phone width: the owner sets it up from a phone on its setup Wi-Fi. Its port is the
// internet's and its LAN side is its own radio, so the wizard has no Your network step, no step names
// a cable the box doesn't have, the Wi-Fi can't be kept off, and the Ready step says only how to hand
// over to the household Wi-Fi. The phone's page confirms the handover by itself once Activate has put
// the household Wi-Fi in place.
import type { Page } from '@playwright/test'
import { PASSWORD, expect, test, type Testbed } from './testbed'

const PHONE = '02:00:00:00:00:05'

const button = (page: Page, name: string) => page.getByRole('button', { name, exact: true })
const heading = (page: Page, name: string) => page.getByRole('heading', { name })

/** How many bars the wizard's progress has: one per step it has. */
const bars = (page: Page) => page.locator('[aria-hidden="true"] > span.rounded-full').count()

/** The Wi-Fi the core last handed the box's own radio: `null` for the setup Wi-Fi. */
async function onTheRadio(testbed: Testbed): Promise<string | null | undefined> {
  return (JSON.parse(await testbed.sim('show')).wifi as { name: string | null } | null)?.name
}

/** Nothing on the page names a cable, a wired device or plugging one in. */
async function namesNoCable(page: Page) {
  await expect(page.getByText(/cable|wired|plug/i)).toHaveCount(0)
}

test('the whole wizard on a box with one port, from the setup Wi-Fi to the household Wi-Fi, which the phone confirms', async ({ testbed }) => {
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  await expect.poll(() => onTheRadio(testbed), 'the setup Wi-Fi').toBeNull()
  await testbed.sim('join', PHONE)
  await testbed.device(PHONE, 'phone')
  const page = await testbed.phone({ device: PHONE })
  await page.goto('/')
  await button(page, 'Set up').click()

  // The check: the cable goes into the box's one port.
  await expect(heading(page, 'Checking your router')).toBeVisible()
  await expect(page.getByText('Plug the internet cable into port 1')).toBeVisible()
  await testbed.sim('upstream', '1', '--internet')
  await expect(page.getByText('Port 1 · Connected')).toBeVisible()
  await namesNoCable(page)
  await button(page, 'Next').click()

  // The password, then the Wi-Fi at once: nothing can be found on the LAN side.
  await expect(heading(page, 'Admin password')).toBeVisible()
  await page.getByLabel('Admin password').fill(PASSWORD)
  await button(page, 'Next').click()
  await expect(heading(page, 'Your Wi-Fi')).toBeVisible()
  expect(await bars(page), 'no Your network step').toBe(6)
  const name = await page.getByRole('textbox', { name: 'Wi-Fi name', exact: true }).inputValue()
  await expect(page.getByRole('switch')).toHaveCount(0)
  await expect(page.getByText(/keep wi-fi|wi-fi off|disable/i)).toHaveCount(0)
  await namesNoCable(page)
  await button(page, 'Next').click()

  await expect(heading(page, 'Your devices')).toBeVisible()
  await namesNoCable(page)
  await button(page, 'Next').click()

  // Ready says only how to hand over, in one line.
  await expect(heading(page, 'Ready')).toBeVisible()
  await expect(page.getByText(`After Activate, join the Wi-Fi ${name}, then come back to this page.`)).toBeVisible()
  await expect(page.getByText(/setup Wi-Fi|Home → Wi-Fi|90 seconds/)).toHaveCount(0)
  await namesNoCable(page)
  await button(page, 'Activate').click()

  // The household Wi-Fi takes the setup Wi-Fi's place; the phone joins it, and its page, back on the
  // router, confirms the handover by itself.
  await expect(page.getByRole('navigation', { name: 'Tabs' })).toBeVisible()
  await expect.poll(() => onTheRadio(testbed), 'the household Wi-Fi').toBe(name)
  await testbed.sim('join', PHONE)
  await testbed.signIn()
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status, 'confirmed by the phone').toBe(404)
  const [activated] = ((await testbed.get('/api/v1/revisions')).body as { items: { status: { summary: string } }[] }).items
  expect(activated.status.summary, 'kept, not reverted').toBe('Activated')
  expect(await onTheRadio(testbed)).toBe(name)
})
