// Which sites a group's devices use, and for how long (#390), at phone width. The simulator's devices use
// sites as `wrenway-sim site-traffic` says, and the core counts them once a minute.
import type { Page } from '@playwright/test'
import { expect, test, type Testbed } from './testbed'

const TABLET = '02:00:00:00:00:01'

/** An appliance with a tablet in a group of its own, Children, and the group's sheet open on a phone. */
async function children(testbed: Testbed): Promise<Page> {
  await testbed.start()
  await testbed.sim('upstream', '1', '--internet')
  await testbed.activate()
  const { body } = await testbed.request('POST', '/api/v1/groups', { spec: { name: 'Children' } })
  await testbed.device(TABLET, 'tablet', (body as { id: string }).id)
  const page = await testbed.phone({ signedIn: true })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Tabs' }).getByRole('button', { name: 'Family' }).click()
  await page.getByRole('button', { name: /^Children/ }).click()
  return page
}
const row = (page: Page, sheet: string) => page.getByRole('dialog', { name: sheet, exact: true }).getByRole('button', { name: /^Sites/ })

test('the owner turns it on for a group, sees how long each site was used, and erases it (#390)', async ({ testbed }) => {
  // The core counts once a minute.
  test.setTimeout(150_000)
  const page = await children(testbed)
  await expect(row(page, 'Children')).toHaveText(/^SitesOff/)
  await row(page, 'Children').click()
  const sites = page.getByRole('dialog', { name: 'Children’s sites' })
  await expect(sites.getByRole('button', { name: 'Week' })).toBeHidden()
  await sites.getByRole('switch', { name: 'Track time per site' }).click()
  await expect(sites.getByText('Nothing used.')).toBeVisible()
  await testbed.sim('site-traffic', TABLET, 'rr1.googlevideo.com', '4000000', '100000')
  await testbed.sim('site-traffic', TABLET, 'www.example.com', '2000000', '100000')
  await testbed.sim('site-traffic', TABLET, 'ads.doubleclick.net', '100000', '1000')

  const youtube = sites.getByRole('button', { name: /^YouTube/ })
  await expect(youtube).toContainText(/^YouTube[12] min/, { timeout: 100_000 })
  await expect(sites.getByRole('listitem')).toContainText([/^YouTube/, /^example\.com/, /^Other/])
  await youtube.click()
  await expect(sites.getByRole('listitem').first()).toContainText(/tablet[12] min.*googlevideo\.com\d+(\.\d)? MB/)

  await page.keyboard.press('Escape')
  await expect(row(page, 'Children')).toContainText(/YouTube [12] min · example\.com [12] min/, { timeout: 40_000 })
  await page.getByRole('dialog', { name: 'Children', exact: true }).getByRole('button', { name: /^tablet/ }).click()
  await row(page, 'tablet').click()
  const its = page.getByRole('dialog', { name: 'tablet’s sites' })
  await expect(its.getByRole('button', { name: /^YouTube/ })).toBeVisible()
  await expect(its.getByRole('switch')).toHaveCount(0)

  // Turned off, what is kept can still be seen and erased.
  await testbed.request('PATCH', '/api/v1/groups/1', { spec: { count_sites: false } })
  await its.getByRole('button', { name: 'Erase' }).click()
  const ask = page.getByRole('alertdialog', { name: 'Erase tablet’s sites?' })
  await ask.getByRole('button', { name: 'Erase' }).click()
  await expect(its.getByText('Nothing used.')).toBeVisible()
  await expect(its.getByRole('button', { name: 'Erase' })).toBeHidden()
  await page.keyboard.press('Escape')
  await expect(row(page, 'tablet')).toBeHidden()
})

test('the sites go by the day, week and month, back to the first day kept, the ten used the longest first (#390)', async ({ testbed }) => {
  const asked: string[] = []
  const site = (n: number) => ({ site: `site${n}.example`, name: `site${n}.example`, minutes: 200 - 10 * n, received_bytes: 1e8, sent_bytes: 0, domains: [], devices: [] })
  const page = await children(testbed)
  await page.route(/\/api\/v1\/groups\/1\/sites\?/, (route) => {
    const query = new URL(route.request().url()).searchParams
    const [period, date] = [query.get('period')!, query.get('date') ?? '2030-06-13']
    asked.push(`${period} ${query.get('date')}`)
    const [from, until] = { day: [date, date], week: date < '2030-06-10' ? ['2030-06-03', '2030-06-10'] : ['2030-06-10', '2030-06-17'], month: ['2030-06-01', '2030-07-01'] }[period]!
    const sites = from === '2030-06-03' ? [] : Array.from({ length: 12 }, (_, n) => site(n))
    return route.fulfill({ json: { period, from, until, today: '2030-06-13', kept_since: '2030-06-05', sites, other: { received_bytes: 5e6, sent_bytes: 0 } } })
  })
  await row(page, 'Children').click()
  const sites = page.getByRole('dialog', { name: 'Children’s sites' })
  const [earlier, later] = ['Earlier', 'Later'].map((name) => sites.getByRole('button', { name }))
  const heading = sites.getByRole('heading', { level: 3 })

  await expect(heading).toHaveText('10–16 Jun 2030')
  await expect(later).toBeDisabled()
  await expect(sites.getByRole('listitem')).toHaveCount(10)
  await expect(sites.getByRole('listitem').first()).toHaveText('site0.example3 h 20 min100 MB')
  await sites.getByRole('button', { name: 'Show all 12' }).click()
  await expect(sites.getByRole('listitem')).toHaveCount(13)
  await expect(sites.getByRole('listitem').last()).toHaveText('Other5 MB')

  await earlier.click()
  await expect(heading).toHaveText('3–9 Jun 2030')
  await expect(sites.getByRole('listitem')).toHaveText(['Other5 MB'])
  await expect(earlier).toBeDisabled()
  await later.click()
  await expect(heading).toHaveText('10–16 Jun 2030')
  await sites.getByRole('button', { name: 'Month' }).click()
  await expect(heading).toHaveText('June 2030')
  await sites.getByRole('button', { name: 'Day' }).click()
  await expect(heading).toHaveText('Thu 13 Jun 2030')
  expect(asked.slice(0, 5)).toEqual(['week null', 'week 2030-06-03', 'week 2030-06-10', 'month null', 'day null'])

  await earlier.click()
  await sites.getByRole('button', { name: 'Erase' }).click()
  await page.getByRole('alertdialog').getByRole('button', { name: 'Erase' }).click()
  await expect.poll(() => asked.at(-1), 'back at today').toBe('day null')
})
