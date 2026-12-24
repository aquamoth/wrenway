// Plugins from the core to the simulated box and back (docs/design/plugins.md): the core fetches the example
// plugin the simulator publishes, the simulator runs it, and the core asks it how it is over its own socket.
// Then the same from the owner's side, at phone width: Plugins on the Settings tab, the list, and the
// plugin's sheet in each of its states.
import { readdir, rename } from 'node:fs/promises'
import path from 'node:path'
import type { Page, WebSocketRoute } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

/** What the REST API says of the example plugin now, in short. */
async function example(testbed: Testbed) {
  const { body } = await testbed.get('/api/v1/plugins/example')
  const { stage, version, update, failed, says } = (body as { status: Record<string, unknown> }).status
  return { stage, version, update, failed, says: (says as { text: string } | null)?.text ?? null }
}

for (const transport of ['unix', 'tcp'] as const) {
  test.describe(`over ${transport}`, () => {
    test.use({ transport })
    test.skip(transport === 'unix' && process.platform === 'win32', 'Windows has no Unix sockets')

    test('a plugin is installed, updated, and outlives the core, its box and an update that never works', async ({ testbed }) => {
      await testbed.start()
      await testbed.activate()
      await testbed.request('POST', '/api/v1/plugins/check')
      expect((await testbed.request('POST', '/api/v1/plugins/example/install')).status).toBe(202)
      const installed = { stage: 'running', version: '1.0.0', update: null, failed: null, says: 'Hello. Started once.' }
      await expect.poll(() => example(testbed)).toEqual(installed)

      await testbed.sim('plugin-list', '1.1.0')
      await testbed.request('POST', '/api/v1/plugins/check')
      await testbed.request('POST', '/api/v1/plugins/example/update')
      await expect.poll(() => example(testbed)).toMatchObject({ stage: 'running', version: '1.1.0' })

      await testbed.restartCore()
      await testbed.signIn()
      await expect.poll(() => example(testbed)).toEqual({ ...installed, version: '1.1.0', says: 'Hello. Started 2 times.' })

      await testbed.sim('plugin-list', '1.2.0')
      await testbed.request('POST', '/api/v1/plugins/check')
      expect(await example(testbed)).toMatchObject({ update: '1.2.0' })
      await testbed.request('POST', '/api/v1/plugins/example/update')
      await expect.poll(() => example(testbed)).toMatchObject({ stage: 'running', version: '1.1.0', failed: '1.2.0', update: null })

      // Another box in its place, without the files: they are fetched again, sooner when the owner looks.
      await testbed.restartSimulator()
      await expect(async () => {
        await testbed.request('POST', '/api/v1/plugins/check')
        expect(await example(testbed)).toMatchObject({ stage: 'running', says: 'Hello. Started once.' })
      }).toPass({ timeout: 15_000 })
    })
  })
}

// ---- the web UI ----

const settings = (page: Page) => page.getByRole('main').getByRole('button', { name: 'Plugins' })
const list = (page: Page) => page.getByRole('dialog', { name: 'Plugins' })
const row = (page: Page) => list(page).getByRole('button', { name: /^Example (?!Two)/ })
/** Its sheet, by its name, or by its id while the router knows no name of it. */
const sheet = (page: Page) => page.getByRole('dialog', { name: /^example$/i })
const value = (page: Page, label: string) => sheet(page).getByRole('region', { name: 'Details' }).locator('div', { has: page.getByText(label, { exact: true }) }).getByRole('definition')
/** The buttons and links at the sheet's foot, under everything it scrolls. */
const foot = (page: Page) => sheet(page).locator('.pb-6').locator('button, a')

async function screenshot(page: Page, name: string) {
  // Past the sheet's slide.
  await page.waitForTimeout(400)
  await page.screenshot({ path: test.info().outputPath(`${name}.png`), animations: 'disabled' })
}

/** An activated router and a signed-in phone on the list of plugins. */
async function plugins(testbed: Testbed): Promise<Page> {
  await testbed.start()
  await testbed.activate()
  return openList(testbed)
}

async function openList(testbed: Testbed): Promise<Page> {
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/#settings')
  await settings(page).click()
  await expect(list(page)).toBeVisible()
  return page
}

/** As `plugins`, with the example installed and its sheet open. */
async function installed(testbed: Testbed): Promise<Page> {
  const page = await plugins(testbed)
  await row(page).click()
  await foot(page).getByText('Install').click()
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')
  return page
}

/** The simulator lists something else, and the owner opens the list, which has the router ask for it. */
async function lists(testbed: Testbed, page: Page, listing: string) {
  await testbed.sim('plugin-list', listing)
  await page.keyboard.press('Escape')
  await expect(sheet(page)).toHaveCount(0)
  await page.keyboard.press('Escape')
  await expect(list(page)).toHaveCount(0)
  await settings(page).click()
}

test('a plugin is found on the Settings tab, installed from its sheet, and set as the owner likes', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  const page = await testbed.phone({ signedIn: true })
  // The simulator's file comes at once: the page is told it is under way for as long as the test likes.
  type Item = { status: object }
  let socket: WebSocketRoute | undefined
  let latest: Item | undefined
  let held = false
  await page.routeWebSocket('**/api/v1/events', (ws) => {
    socket = ws
    const server = ws.connectToServer()
    ws.onMessage((message) => server.send(message))
    server.onMessage((text) => {
      const message = JSON.parse(String(text)) as { topic: string; item?: Item }
      if (message.topic === 'plugins' && message.item) latest = message.item
      if (!held || message.topic !== 'plugins') ws.send(text)
    })
  })
  const tell = (status: object) => socket!.send(JSON.stringify({ topic: 'plugins', kind: 'changed', item: { ...latest, status: { ...latest!.status, ...status } } }))

  await page.goto('/#settings')
  await settings(page).click()
  await expect(list(page).getByRole('region')).toHaveCount(1)
  await expect(list(page).getByRole('region', { name: 'On offer' }).getByRole('button')).toHaveText(['ExampleSays hello, and counts how many times it has started.›'])
  await screenshot(page, 'list-on-offer')
  await row(page).click()
  await expect(value(page, 'State')).toHaveText('Not installed')
  await expect(foot(page)).toHaveText(['Install'])
  await screenshot(page, 'on-offer')

  held = true
  await foot(page).getByText('Install').click()
  await expect.poll(() => (latest?.status as { stage?: string })?.stage).toBe('running')
  tell({ stage: 'installing', percent: 42, version: null, to: '1.0.0', says: null, settings: [] })
  const ring = sheet(page).getByRole('progressbar', { name: 'Installing' })
  await expect(ring).toHaveAttribute('aria-valuenow', '42')
  await expect(value(page, 'State')).toHaveText('Installing…')
  await expect(foot(page)).toHaveText(['Remove'])
  await screenshot(page, 'installing')
  held = false
  tell({})
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')
  await expect(value(page, 'Version')).toHaveText('1.0.0')
  await expect(ring).toHaveCount(0)
  await expect(foot(page)).toHaveText(['Remove'])
  await screenshot(page, 'running')

  // Its settings are saved as they are made, and it says so itself.
  const greeting = sheet(page).getByRole('textbox', { name: 'Greeting' })
  await greeting.fill('Good evening')
  await greeting.press('Enter')
  await expect(value(page, 'State')).toHaveText('Good evening. Started once.')
  await sheet(page).getByRole('combobox', { name: 'Ends with' }).selectOption({ label: 'An exclamation mark' })
  await expect(value(page, 'State')).toHaveText('Good evening! Started once.')
  const groups = sheet(page).getByRole('group', { name: 'Greets' })
  await groups.getByRole('button', { name: 'Home' }).click()
  await groups.getByRole('button', { name: 'Visitors' }).click()
  await expect(value(page, 'State')).toHaveText('Good evening, Home and Visitors! Started once.')
  await expect(groups.getByRole('button', { pressed: true })).toHaveText(['Home', 'Visitors'])
  await screenshot(page, 'settings-changed')
  await groups.getByRole('button', { name: 'Home' }).click()
  await expect(value(page, 'State')).toHaveText('Good evening, Visitors! Started once.')
  // Empty is a text too.
  await greeting.fill('')
  await greeting.press('Enter')
  await expect(value(page, 'State')).toHaveText(', Visitors! Started once.')
  await expect(greeting).toHaveValue('')
  await greeting.fill('  ')
  await greeting.press('Enter')
  await expect(greeting, 'as it is saved').toHaveValue('')

  await page.keyboard.press('Escape')
  await expect(list(page).getByRole('region')).toHaveCount(1)
  await expect(list(page).getByRole('region', { name: 'Installed' }).getByRole('button')).toHaveText(['Example, Visitors! Started once.›'])
  await screenshot(page, 'list-installed')
})

test('an update is on trial, and kept; one that stops is not, and the version before runs', async ({ testbed }) => {
  const page = await installed(testbed)
  await lists(testbed, page, '1.1.0')
  await expect(row(page)).toContainText('Update available')
  await screenshot(page, 'list-update')
  await row(page).click()
  await expect(foot(page)).toHaveText(['Update to 1.1.0', 'Remove'])
  await screenshot(page, 'update')
  await foot(page).getByText('Update to 1.1.0').click()
  const ring = sheet(page).getByRole('progressbar', { name: 'Updating' })
  await expect(ring).toBeVisible()
  await expect(value(page, 'State')).toHaveText('Updating to 1.1.0…')
  await expect(value(page, 'Version')).toHaveText('1.0.0')
  await screenshot(page, 'updating')
  await expect(value(page, 'State')).toHaveText('Hello. Started 2 times.')
  await expect(value(page, 'Version')).toHaveText('1.1.0')
  await expect(foot(page)).toHaveText(['Remove'])

  await lists(testbed, page, '1.2.0')
  await row(page).click()
  await foot(page).getByText('Update to 1.2.0').click()
  await expect(value(page, 'Version')).toHaveText("1.2.0 didn't work. 1.1.0 runs.")
  await expect(foot(page), 'it is offered again only once there is a newer one').toHaveText(['Remove'])
  await screenshot(page, 'update-failed')
})

test('an update that never runs says why, and is still there to try again', async ({ testbed }) => {
  const page = await installed(testbed)
  await lists(testbed, page, '1.1.0')
  await row(page).click()
  await testbed.sim('plugin', 'refused')
  await foot(page).getByText('Update to 1.1.0').click()
  await expect(value(page, 'Version')).toHaveText("1.1.0 couldn't be used. 1.0.0 runs.")
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')
  await expect(foot(page)).toHaveText(['Update to 1.1.0', 'Remove'])
  await screenshot(page, 'update-refused')
  await testbed.sim('plugin', 'as-packed')

  // Listed, but not to be fetched: the plugin runs on, and shows how it is.
  const name = (await readdir(testbed.plugins)).find((file) => file.includes('1.1.0'))!
  const [file, aside] = [path.join(testbed.plugins, name), path.join(testbed.plugins, 'aside')]
  await rename(file, aside)
  await foot(page).getByText('Update to 1.1.0').click()
  await expect(value(page, 'Version')).toHaveText("1.1.0 couldn't be fetched. 1.0.0 runs.")
  await expect(value(page, 'State'), 'the simulator started it again as the file was mended').toHaveText('Hello. Started 2 times.')
  await expect(foot(page)).toHaveText(['Update to 1.1.0', 'Remove'])
  await screenshot(page, 'update-not-fetched')
  await rename(aside, file)

  await foot(page).getByText('Update to 1.1.0').click()
  await expect(value(page, 'Version')).toHaveText('1.1.0')
})

test('a text is saved whole, once the owner is done with it, and shows what the router has', async ({ testbed }) => {
  const page = await installed(testbed)
  const greeting = sheet(page).getByRole('textbox', { name: 'Greeting' })
  const patches: unknown[] = []
  page.on('request', (request) => request.method() === 'PATCH' && patches.push(request.postDataJSON()))
  await greeting.fill('')
  // Slower than a field that saves as one types.
  await greeting.pressSequentially('Hey', { delay: 600 })
  await page.waitForTimeout(600)
  expect(patches).toEqual([])
  await greeting.press('Enter')
  await expect(value(page, 'State')).toHaveText('Hey. Started once.')
  expect(patches).toEqual([{ spec: { settings: { greeting: 'Hey' } } }])

  // Set elsewhere while it has the focus: it shows that once it is left.
  await greeting.focus()
  await testbed.request('PATCH', '/api/v1/plugins/example', { spec: { settings: { greeting: 'Other' } } })
  await expect(value(page, 'State')).toHaveText('Other. Started once.')
  await greeting.blur()
  await expect(greeting).toHaveValue('Other')

  // Dismissing the sheet saves it too.
  await greeting.fill('Bye')
  await page.mouse.click(200, 10)
  await expect(sheet(page)).toHaveCount(0)
  await expect(row(page)).toContainText('Bye. Started once.')
})

test('a plugin that asks for the owner has a link to go on with, in a tab of its own', async ({ testbed }) => {
  const page = await installed(testbed)
  await sheet(page).getByRole('switch', { name: 'Ask me to sign in' }).click()
  await expect(value(page, 'State')).toHaveText('Waiting for you to sign in')
  const link = foot(page).getByText('Sign in · example.com')
  await expect(link).toHaveAttribute('href', 'https://example.com/sign-in')
  await expect(link).toHaveAttribute('target', '_blank')
  await expect(link).toHaveAttribute('rel', 'noopener noreferrer')
  await screenshot(page, 'sign-in')

  // Its next version is then the second thing to do.
  await lists(testbed, page, '1.1.0')
  await expect(row(page)).toContainText('Waiting for you to sign in')
  await row(page).click()
  await expect(foot(page)).toHaveText(['Sign in · example.com', 'Update to 1.1.0', 'Remove'])
  await screenshot(page, 'sign-in-and-update')
  await sheet(page).getByRole('switch', { name: 'Ask me to sign in' }).click()
  await expect(foot(page)).toHaveText(['Update to 1.1.0', 'Remove'])
})

test('a plugin that is set up in steps lists them, ticks them off, and says how the next one is done', async ({ testbed }) => {
  const page = await installed(testbed)
  const setUp = sheet(page).getByRole('region', { name: 'Set up' })
  const steps = setUp.getByRole('listitem')
  await expect(setUp).toHaveCount(0)
  await sheet(page).getByRole('switch', { name: 'Ask me to sign in' }).click()
  await expect(steps).toHaveText(['1Choose who to greetTap the access groups under Greets, below.', '2Sign in at example.com'])
  await expect(steps.nth(0)).toHaveAttribute('aria-current', 'step')
  await screenshot(page, 'steps')

  await sheet(page).getByRole('group', { name: 'Greets' }).getByRole('button', { name: 'Home' }).click()
  await expect(steps).toHaveText(['✓Those chosen are greetedSee it · example.com', '2Sign in at example.comUse any account.Press Continue.'])
  await expect(steps.nth(0).getByRole('img', { name: 'Done' })).toBeVisible()
  await expect(steps.nth(1)).toHaveAttribute('aria-current', 'step')
  const link = steps.nth(0).getByRole('link', { name: 'See it · example.com' })
  await expect(link).toHaveAttribute('href', 'https://example.com/greeted')
  await expect(link).toHaveAttribute('target', '_blank')
  await expect(link).toHaveAttribute('rel', 'noopener noreferrer')
  await expect(foot(page)).toHaveText(['Sign in · example.com', 'Remove'])
  await screenshot(page, 'steps-next')
})

test('a plugin that stops says so, and one that says what it should not is shown as plain text', async ({ testbed }) => {
  const page = await installed(testbed)
  await testbed.sim('plugin', 'stops')
  await expect(value(page, 'State')).toHaveText('Not working')
  await screenshot(page, 'not-working')
  await testbed.sim('plugin', 'hostile')
  await expect(value(page, 'State')).toContainText('<img src=x onerror=alert(1)>', { timeout: 20_000 })
  await expect(sheet(page).locator('img')).toHaveCount(0)
  await expect(foot(page), 'its link leads nowhere').toHaveText(['Remove'])
  await screenshot(page, 'hostile')
  await testbed.sim('plugin', 'works')
  await expect(value(page, 'State')).toContainText('Hello.')
  await testbed.sim('plugin-room', '10')
  await expect(value(page, 'State')).toHaveText('The disk is full')
  await screenshot(page, 'disk-full')

  // What the router would refuse is ruled out, not offered.
  await lists(testbed, page, '1.1.0')
  await row(page).click()
  const update = foot(page).getByText('Update to 1.1.0')
  await expect(update).toHaveAttribute('aria-disabled', 'true')
  await expect(update).toHaveAttribute('title', 'Needs 70 MB more disk.')
  await foot(page).getByText('Remove').click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click()
  await expect(foot(page)).toHaveText(['Install'])
  await expect(foot(page).getByText('Install')).toHaveAttribute('aria-disabled', 'true')
  await expect(sheet(page).getByText('Needs 70 MB more disk.'), 'where a phone shows it').toBeVisible()
  await screenshot(page, 'ruled-out')
  await testbed.sim('plugin-room', '1024')
  await expect(foot(page).getByText('Install')).not.toHaveAttribute('aria-disabled')
})

test('a plugin too large for the memory says what it lacks, and is installed once another is removed', async ({ testbed }) => {
  await testbed.start()
  await testbed.activate()
  await testbed.sim('plugin-memory', '110')
  await testbed.sim('plugin-list', 'others')
  const page = await openList(testbed)
  const onOffer = list(page).getByRole('region', { name: 'On offer' }).getByRole('button')
  // The third there is, for a Raspberry Pi, isn't listed.
  await expect(onOffer).toHaveText(['BellsRings every hour.›', 'ExampleSays hello, and counts how many times it has started.›'])
  await row(page).click()
  await foot(page).getByText('Install').click()
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')
  await page.keyboard.press('Escape')
  await expect(onOffer).toHaveText(['BellsNeeds 10 MB more memory.›'])
  await screenshot(page, 'list-needs-memory')

  const bells = page.getByRole('dialog', { name: 'Bells' })
  await onOffer.click()
  await expect(bells.getByText('Needs 10 MB more memory.')).toBeVisible()
  await expect(bells.getByRole('button', { name: 'Install' })).toHaveAttribute('aria-disabled', 'true')
  await screenshot(page, 'needs-memory')
  await page.keyboard.press('Escape')
  await expect(bells).toHaveCount(0)

  await row(page).click()
  await foot(page).getByText('Remove').click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click()
  await expect(value(page, 'State')).toHaveText('Not installed')
  await page.keyboard.press('Escape')
  await list(page).getByRole('button', { name: /^Bells/ }).click()
  await bells.getByRole('button', { name: 'Install' }).click()
  await expect(bells.getByText('Started once.')).toBeVisible()

  // As on a smaller router that its configuration was restored on.
  await testbed.sim('plugin-memory', '60')
  await expect(bells.getByText('Needs 40 MB more memory.')).toHaveCount(1)
  await screenshot(page, 'installed-needs-memory')
})

test('Remove asks first, erases its data, and leaves it on offer', async ({ testbed }) => {
  const page = await installed(testbed)
  const dialog = page.getByRole('alertdialog', { name: 'Remove Example?' })
  await foot(page).getByText('Remove').click()
  await expect(dialog).toContainText('Its data is erased.')
  await screenshot(page, 'remove')
  await dialog.getByRole('button', { name: 'Cancel' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')

  await foot(page).getByText('Remove').click()
  await dialog.getByRole('button', { name: 'Remove' }).click()
  await expect(dialog).toHaveCount(0)
  await expect(value(page, 'State')).toHaveText('Not installed')
  await expect(sheet(page).getByRole('region', { name: 'Settings' })).toHaveCount(0)
  await expect(foot(page)).toHaveText(['Install'])
  // It counts from the first start again.
  type States = { plugin_states: { plugins: { state: string }[] } }
  await expect.poll(async () => (JSON.parse(await testbed.sim('show')) as States).plugin_states.plugins.every((p) => p.state === 'erased')).toBe(true)
  await foot(page).getByText('Install').click()
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')

  // Removed elsewhere while this page asks: installed again, it isn't asked about.
  await foot(page).getByText('Remove').click()
  await expect(dialog).toBeVisible()
  await testbed.request('DELETE', '/api/v1/plugins/example')
  await expect(dialog).toHaveCount(0)
  await foot(page).getByText('Install').click()
  await expect(value(page, 'State')).toContainText('Hello.')
  await expect(dialog).toHaveCount(0)
})

test('what only the root account may do says so, and changes nothing', async ({ testbed }) => {
  // This build has no other account to sign in to: the router's own answer to one is given here.
  const page = await plugins(testbed)
  const message = 'Only the root account may install plugins.'
  await page.route('**/api/v1/plugins/example/install', (route) => route.fulfill({ status: 403, json: { code: 'root_only', message } }))
  await row(page).click()
  await foot(page).getByText('Install').click()
  await expect(page.getByText(message)).toBeVisible()
  await expect(value(page, 'State')).toHaveText('Not installed')
  await expect(foot(page)).toHaveText(['Install'])
  await screenshot(page, 'not-root')
})

test('without the internet the list waits, and comes by itself; and so does an installed one without its files', async ({ testbed }) => {
  test.slow()
  await testbed.start()
  await testbed.activate()
  await testbed.sim('plugin-list', 'unreachable')
  const page = await openList(testbed)
  await expect(list(page).getByRole('region', { name: 'On offer' }).getByRole('status')).toHaveText("The list couldn't be fetched")
  await screenshot(page, 'list-waiting')
  await testbed.sim('plugin-list', '1.0.0')
  await expect(row(page)).toBeVisible({ timeout: 15_000 })
  await row(page).click()
  await foot(page).getByText('Install').click()
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')

  // As after a restore onto another box: installed, and nothing of it here.
  await testbed.stopCore()
  await testbed.restartSimulator()
  await testbed.sim('plugin-list', 'unreachable')
  await testbed.startCore()
  await expect(value(page, 'State')).toHaveText('Waiting to be fetched', { timeout: 15_000 })
  await expect(foot(page)).toHaveText(['Remove'])
  await screenshot(page, 'waiting')
  await testbed.sim('plugin-list', '1.0.0')
  await expect(value(page, 'State')).toHaveText('Hello. Started once.', { timeout: 15_000 })
})

test('the list comes by itself after the core restarted under it, or was away as it opened', async ({ testbed }) => {
  const page = await plugins(testbed)
  await expect(row(page)).toBeVisible()
  // The core keeps the list in memory alone, and never asks for it by itself without a plugin: only the
  // page does.
  const offers = async () => ((await testbed.get('/api/v1/plugins')).body as { offers: string }).offers
  await testbed.restartCore()
  await expect.poll(offers, { timeout: 15_000 }).toBe('known')
  await expect(row(page)).toBeVisible()

  await page.keyboard.press('Escape')
  await expect(list(page)).toHaveCount(0)
  await testbed.stopCore()
  await settings(page).click()
  await expect(list(page)).toBeVisible()
  await testbed.startCore()
  await expect.poll(offers, { timeout: 15_000 }).toBe('known')
  await expect(row(page)).toBeVisible()
})

test('one that needs a newer Wrenway, one whose file is damaged, and one no longer made say so', async ({ testbed }) => {
  const page = await plugins(testbed)
  await lists(testbed, page, 'newer-wrenway')
  await expect(row(page)).toContainText('Needs a newer Wrenway')
  await screenshot(page, 'list-newer-wrenway')
  await row(page).click()
  await expect(value(page, 'State')).toHaveText('Needs a newer Wrenway')
  await expect(foot(page)).toHaveCount(0)
  await screenshot(page, 'newer-wrenway')

  await lists(testbed, page, '1.0.0')
  await testbed.sim('plugin', 'refused')
  await row(page).click()
  await foot(page).getByText('Install').click()
  await expect(value(page, 'State')).toHaveText("The file couldn't be used")
  await expect(foot(page)).toHaveText(['Try again', 'Remove'])
  await screenshot(page, 'refused')
  // The page says so already: only the router tells when this try has ended too.
  const again = page.waitForResponse('**/api/v1/plugins/example/install')
  await foot(page).getByText('Try again').click()
  await again
  await expect.poll(async () => ((await testbed.get('/api/v1/plugins/example')).body as { status: { stage: string } }).status.stage).toBe('refused')
  await expect(value(page, 'State')).toHaveText("The file couldn't be used")

  await testbed.sim('plugin', 'as-packed')
  await foot(page).getByText('Try again').click()
  await expect(value(page, 'State')).toHaveText('Hello. Started once.')
  await expect(value(page, 'Version')).toHaveText('1.0.0')
  await lists(testbed, page, 'withdrawn')
  await expect(row(page)).toContainText('No longer updated')
  await screenshot(page, 'list-withdrawn')
  await row(page).click()
  await expect(value(page, 'Version')).toHaveText('1.0.0, no longer updated')
  await screenshot(page, 'withdrawn')
  await sheet(page).getByRole('button', { name: 'Example Two' }).click()
  await expect(page.getByRole('dialog', { name: 'Example Two' }).getByRole('button', { name: 'Install' })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page.getByRole('dialog', { name: 'Example Two' })).toHaveCount(0)
  // Once removed it is no more: its sheet goes with it.
  await foot(page).getByText('Remove').click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Remove' }).click()
  await expect(sheet(page)).toHaveCount(0)
  await expect(list(page).getByRole('button', { name: /^Example / })).toHaveText([/^Example Two/])
})
