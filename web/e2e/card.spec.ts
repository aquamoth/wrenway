// The first page of a box that runs from its card (a Raspberry Pi), at phone width
// (docs/design/first-boot.md: The card is the drive): it is never live, so it welcomes as an
// installed router does and offers no Install. When the card couldn't take its /var and its second
// slot at this boot (`wrenway-sim run --card`), a line says so first, and what to do.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

async function screenshot(page: Page, name: string) {
  await page.screenshot({ path: test.info().outputPath(`${name}.png`) })
}

/** A phone on the first page of a fresh box started with `args`. */
async function firstPage(testbed: Testbed, args: string[]): Promise<Page> {
  await testbed.startSimulator(args)
  await testbed.startCore()
  const page = await testbed.phone({ onlyThisCertificate: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Welcome to Wrenway', level: 1 })).toBeVisible()
  await expect(page.getByText('Set your router up step by step')).toBeVisible()
  return page
}

test('a card too small for its partitions says so on the first page, which offers no install', async ({ testbed }) => {
  const page = await firstPage(testbed, ['--card', 'too-small'])

  await expect(page.getByText('This card is too small: nothing is kept after power off. Write Wrenway to a card of 4 GB or more.')).toBeVisible()
  await expect(page.getByText('USB stick')).toHaveCount(0)
  await expect(page.getByText('Install on this box')).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Set up' })).toBeVisible()
  await screenshot(page, 'card-too-small')
  const system = (await testbed.request('GET', '/api/v1/system')).body as { status: { live: boolean; card: string | null } }
  expect(system.status).toMatchObject({ live: false, card: 'too_small' })
})

test('a card that couldn\'t be set up says so on the first page', async ({ testbed }) => {
  const page = await firstPage(testbed, ['--card', 'failed'])

  await expect(page.getByText("This card couldn't be set up: nothing is kept after power off. Write Wrenway to the card again, or to another one.")).toBeVisible()
  await expect(page.getByText('Install on this box')).toHaveCount(0)
})

test('a box whose card took its partitions welcomes as an installed router, with no line of its own', async ({ testbed }) => {
  const page = await firstPage(testbed, [])

  await expect(page.getByText('This card')).toHaveCount(0)
})
