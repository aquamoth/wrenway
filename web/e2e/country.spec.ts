// The country the box is in (#274), at phone width, on a box with a radio of its own: the wizard's
// Wi-Fi step asks for it, with the country of the browser's time zone preselected; Next saves it, and
// from Activate on the box's radio follows it. Settings changes it later, and the radio follows at
// once. A box served only by access points isn't asked (wifi.spec.ts, settings.spec.ts).
import { expect, test } from './testbed'

test.use({ timeZone: 'Pacific/Auckland' })

type Wifi = { spec: { name: string; country?: string } }

test('the Wi-Fi step asks for the country with the time zone’s preselected, and the radio follows it from Activate on and after Settings changes it', async ({ testbed }) => {
  // A bare board (#271): one port, and a radio that serves one network at a time.
  await testbed.startSimulator(['--ports', '1', '--radio', 'one-network'])
  await testbed.startCore()
  const shown = async () => JSON.parse(await testbed.sim('show')).wifi
  const wifi = async () => (await testbed.get('/api/v1/wifi')).body as Wifi
  await testbed.savePassword()
  // The box's radio brings the step in once the core reaches the HAL; until then it is refused.
  await expect.poll(async () => (await testbed.request('PATCH', '/api/v1/setup', { spec: { step: 'wifi' } })).status).toBe(200)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await expect(page.getByRole('heading', { name: 'Your Wi-Fi' })).toBeVisible()

  const country = page.getByRole('combobox', { name: 'Country' })
  await expect(country).toHaveValue('NZ')
  await expect(country.locator('option:checked')).toHaveText('New Zealand')
  expect((await wifi()).spec.country, 'suggested, not yet answered').toBeUndefined()
  await page.getByRole('button', { name: 'Next', exact: true }).click()

  await expect(page.getByRole('heading', { name: 'Your devices' })).toBeVisible()
  expect((await wifi()).spec.country).toBe('NZ')
  await expect.poll(shown, 'the setup Wi-Fi follows no country').toEqual({ name: null, country: null, on_screen: true, on_router: true })
  const { name } = (await wifi()).spec
  await testbed.activate()
  await expect.poll(shown).toEqual({ name, country: 'NZ', on_screen: true, on_router: true })

  const daily = await testbed.phone({ signedIn: true })
  await daily.goto('/#settings')
  await daily.getByRole('button', { name: 'Wi-Fi country' }).click()
  const sheet = daily.getByRole('dialog', { name: 'Wi-Fi country' })
  await expect(sheet.getByRole('combobox', { name: 'Country' })).toHaveValue('NZ')
  await expect(sheet.getByRole('button', { name: 'Change country' })).toBeDisabled()
  await sheet.getByRole('combobox', { name: 'Country' }).selectOption({ label: 'Chile' })
  await expect(sheet.getByText(/within 90 seconds/)).toBeVisible()
  await sheet.getByRole('button', { name: 'Change country' }).click()

  await expect(sheet).toHaveCount(0)
  await expect.poll(shown).toEqual({ name, country: 'CL', on_screen: true, on_router: true })
  // The page that changed it confirms it, so it stays.
  await expect.poll(async () => (await testbed.get('/api/v1/changesets/pending')).status).toBe(404)
  expect((await wifi()).spec.country).toBe('CL')
})
