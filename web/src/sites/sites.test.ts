import { describe, expect, it } from 'vitest'
import { periodName } from '../traffic/format'
import { steps } from '../traffic/usage'
import { timeText, topText, type SiteUsed, type SitesUsed } from './sites'

describe('the sites', () => {
  it('say how long in hours and minutes', () => {
    expect([1, 45, 60, 200, 1500].map(timeText)).toEqual(['1 min', '45 min', '1 h', '3 h 20 min', '25 h'])
  })

  it('name the two used the longest today, on their row', () => {
    const used = (...sites: [string, number][]) => ({ sites: sites.map(([name, minutes]) => ({ name, minutes }) as SiteUsed) }) as SitesUsed
    expect(topText(used())).toBe('Nothing today')
    expect(topText(used(['YouTube', 72], ['Roblox', 40], ['example.com', 3]))).toBe('YouTube 1 h 12 min · Roblox 40 min')
  })

  it('go by the week from Monday', () => {
    expect(periodName('week', '2030-06-10')).toBe('10–16 Jun 2030')
    expect(periodName('week', '2030-07-29')).toBe('29 Jul – 4 Aug 2030')
    // Thursday the 13th is today; something is kept since the Friday before.
    const kept = '2030-06-07'
    expect(steps({ period: 'week' }, '2030-06-13', kept)).toEqual({ earlier: '2030-06-03', later: undefined, now: true })
    expect(steps({ period: 'week', date: '2030-06-05' }, '2030-06-13', kept)).toEqual({ earlier: undefined, later: '2030-06-10', now: false })
  })
})
