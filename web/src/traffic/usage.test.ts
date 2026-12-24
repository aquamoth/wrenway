import { describe, expect, it } from 'vitest'
import type { Group } from '../api/client'
import { addDays, addMonths, bytesText, hourName, periodName } from './format'
import { partIn, partsOf } from './groups'
import { DELETED } from './recording'
import { barsOf, cellName, comparison, highest, latestDay, roundUp, steps, weekOf, type Asked, type Usage } from './usage'

const GB = 1e9
const groups = ['home', '1', 'visitors'].map((id) => ({ id, spec: { name: id === '1' ? 'Children' : id } }) as Group)
const parts = partsOf(groups)

const bar = (from: string, until: string, ...used: [string | null, number, number][]) => ({
  from,
  until,
  parts: used.map(([group, received_bytes, sent_bytes]) => ({ group, received_bytes, sent_bytes })),
  peak_received_bps: used.length * 100e6,
  peak_sent_bps: used.length * 10e6,
})
const usage = (over: Partial<Usage>): Usage => ({
  period: 'month',
  from: '2030-02-01',
  until: '2030-03-01',
  so_far: false,
  counted_since: '2029-11-20',
  total: { received_bytes: 90 * GB, sent_bytes: 10 * GB },
  before: null,
  bars: [],
  usual_week: { from: '2030-02-01', until: '2030-03-01', hours: Array(7).fill(Array(24).fill(null)), by_hour: Array(24).fill(null), by_weekday: Array(7).fill(null) },
  ...over,
})

describe('amounts', () => {
  it('are in MB, GB or TB, as precise as they are small', () => {
    expect([0, 20_000, 400_000, 82e6, 999.7e6, 4.56e9, 71.4e9, 1.3e12, 14.2e12].map(bytesText)).toEqual(['0', '<0.1 MB', '0.4 MB', '82 MB', '1 GB', '4.6 GB', '71 GB', '1.3 TB', '14.2 TB'])
  })

  it('have a round top on the axis', () => {
    expect([1, 71 * GB, 80 * GB, 81 * GB, 1.3e12].map(roundUp)).toEqual([1, 80 * GB, 80 * GB, 100 * GB, 2e12])
  })
})

describe('periods', () => {
  it('are named by their first day', () => {
    expect([periodName('day', '2026-12-24'), periodName('month', '2026-12-01'), periodName('year', '2026-01-01')]).toEqual(['Thu 24 Dec 2026', 'December 2026', '2026'])
  })

  it('go on over the ends of months and years', () => {
    expect([addDays('2030-01-01', -1), addDays('2028-02-28', 1), addMonths('2029-12-31', 1)]).toEqual(['2029-12-31', '2028-02-29', '2030-01-01'])
  })

  it('go back to where the counting started, and on to now', () => {
    const from = (asked: Asked, since: string | null = '2029-11-20') => steps(asked, '2030-02-14', since)
    expect(from({ period: 'month' })).toEqual({ earlier: '2030-01-01', later: undefined, now: true })
    expect(from({ period: 'month', date: '2030-01-31' })).toEqual({ earlier: '2029-12-01', later: '2030-02-01', now: false })
    expect(from({ period: 'month', date: '2029-11-30' })).toEqual({ earlier: undefined, later: '2029-12-01', now: false })
    expect(from({ period: 'day', date: '2030-02-13' })).toEqual({ earlier: '2030-02-12', later: '2030-02-14', now: false })
    expect(from({ period: 'year' })).toEqual({ earlier: '2029-01-01', later: undefined, now: true })
    expect(from({ period: 'month' }, null)).toMatchObject({ earlier: undefined, later: undefined })
  })

  it('tell the latest day there is', () => {
    const days = [bar('2030-02-01T00:00:00Z', ''), bar('2030-02-02T00:00:00+01:00', '')]
    expect(latestDay(usage({ so_far: true, bars: days }))).toBe('2030-02-02')
    expect(latestDay(usage({ so_far: true }))).toBe('2030-02-01')
    // One that is over: the day after it has begun.
    expect(latestDay(usage({ bars: days }))).toBe('2030-03-01')
  })

  it('compare with the one before, up to the same time while they go on', () => {
    const before = { received_bytes: 40 * GB, sent_bytes: 40 * GB }
    expect(comparison(usage({ before }), 'Total')).toBe('+25 % against January')
    expect(comparison(usage({ before, so_far: true }), 'Upload')).toBe('−75 % against January so far')
    expect(comparison(usage({ before, so_far: true, period: 'day' }), 'Total')).toBe('+25 % against yesterday so far')
    expect(comparison(usage({ before, period: 'day' }), 'Total')).toBe('+25 % against the day before')
    expect(comparison(usage({ before, from: '2030-01-01', period: 'year' }), 'Total')).toBe('+25 % against 2029')
    expect(comparison(usage({}), 'Total')).toBeUndefined()
    expect(comparison(usage({ before: { received_bytes: 0, sent_bytes: 5 } }), 'Download')).toBeUndefined()
  })

  it('compare in plain words however little or much there was before', () => {
    // Of 90 GB.
    const against = (gb: number, so_far = false) => comparison(usage({ before: { received_bytes: gb * GB, sent_bytes: 0 }, so_far }), 'Download')
    expect([90, 90.3, 89.7].map((gb) => against(gb))).toEqual(Array(3).fill('Same as January'))
    expect(against(90, true)).toBe('Same as January so far')
    expect([10, 9, 7.5, 0.9].map((gb) => against(gb))).toEqual(['+800 % against January', '10× January', '12× January', '100× January'])
    expect(against(0.8)).toBeUndefined()
    expect(against(9000)).toBe('−99 % against January')
  })
})

describe('bars', () => {
  it('are one for each day of a month, each group’s part in its order, and open the day', () => {
    const bars = barsOf(usage({ so_far: true, bars: [bar('2030-02-01T00:00:00Z', '2030-02-02T00:00:00Z', ['1', 5, 1], ['gone', 2, 0]), bar('2030-02-02T00:00:00Z', '2030-02-03T00:00:00Z', ['home', 3, 0], [null, 1, 0])] }), 'Total', parts)
    expect(bars).toHaveLength(28)
    expect(bars[0]).toEqual({ label: '1', name: 'Fri 1 Feb 2030', parts: [0, 6, 0, 0, 2], opens: '2030-02-01' })
    expect(bars[1]).toMatchObject({ name: 'Sat 2 Feb 2030 so far', parts: [3, 0, 0, 0, 1] })
    // Not begun.
    expect(bars[2]).toEqual({ label: '3', name: 'Sun 3 Feb 2030', parts: [] })
  })

  it('are a day’s hours as the clocks showed them, 25 when they went back', () => {
    const hours = Array.from({ length: 25 }, (_, n) => {
      const hour = String(n < 3 ? n : n - 1).padStart(2, '0')
      return bar(`2030-10-27T${hour}:00:00+0${n < 3 ? 2 : 1}:00`, '', [null, n, 0])
    })
    const bars = barsOf(usage({ period: 'day', from: '2030-10-27', until: '2030-10-28', bars: hours }), 'Download', [{ key: 'one', name: 'tablet', colour: '' }])
    expect(bars).toHaveLength(25)
    expect(bars.slice(1, 5).map((b) => b.name)).toEqual(['01:00–02:00', '02:00–03:00', '02:00–03:00', '03:00–04:00'])
    expect(bars[24]).toEqual({ label: '23', name: '23:00–24:00', parts: [24], opens: undefined })
  })

  it('go on from the last hour of a day that isn’t over, whether the clocks went forward or back in it', () => {
    const labels = (day: string, ...hours: string[]) =>
      barsOf(usage({ period: 'day', from: day, until: '', so_far: true, bars: hours.map((h) => bar(`${day}T${h}:00:00Z`, '')) }), 'Total', parts).map((b) => b.label)
    const after = (hour: number) => Array.from({ length: 23 - hour }, (_, n) => String(hour + 1 + n).padStart(2, '0'))
    expect(labels('2030-03-31', '00', '01', '03', '04')).toEqual(['00', '01', '03', '04', ...after(4)])
    expect(labels('2030-10-27', '00', '01', '02', '02')).toEqual(['00', '01', '02', '02', ...after(2)])
    expect(labels('2030-02-01', '00')).toEqual(['00', ...after(0)])
    expect(labels('2030-02-01')).toEqual(['00', ...after(0)])
  })

  it('are twelve for a year, and open the month', () => {
    const bars = barsOf(usage({ period: 'year', from: '2030-01-01', until: '2031-01-01', bars: [bar('2030-01-01T00:00:00Z', '', ['home', 1, 1])] }), 'Upload', parts)
    expect(bars).toHaveLength(12)
    expect(bars[0]).toMatchObject({ label: 'Jan', name: 'January 2030', opens: '2030-01-01' })
  })

  it('say the highest speed', () => {
    const month = usage({ bars: [bar('', '', ['home', 1, 1]), bar('', '', ['home', 1, 1], ['1', 1, 1])] })
    expect(highest(month, 'Total', 'Mbit/s')).toBe('Highest 200 Mbit/s down, 20 Mbit/s up')
    expect(highest(month, 'Upload', 'MB/s')).toBe('Highest 2.5 MB/s')
  })
})

describe('a usual week', () => {
  it('is what the appliance worked out, one way or both, and tells what isn’t counted', () => {
    const amount = { received_bytes: 3, sent_bytes: 1, total_bytes: 5 }
    const week = { ...usage({}).usual_week, by_hour: [amount, ...Array(23).fill(null)] }
    expect(weekOf(usage({ usual_week: week }), 'Total')).toMatchObject({ title: 'A usual week in February', byHour: [5, ...Array(23).fill(null)] })
    expect(weekOf(usage({ usual_week: { ...week, from: '2030-01-01', until: '2031-01-01' } }), 'Upload')).toMatchObject({ title: 'A usual week in 2030', byHour: [1, ...Array(23).fill(null)] })
  })

  it('names each cell', () => {
    expect([cellName(0, 8), cellName(6, 18), cellName(7, 24)]).toEqual(['A usual day, 08:00–09:00', 'Saturdays, 18:00–19:00', 'A usual Sunday'])
    expect(hourName(23)).toBe('23:00–24:00')
  })
})

describe('the parts of a chart by group', () => {
  it('are the groups in the appliance’s order, each its own colour, then what is in none', () => {
    expect(parts.map((p) => p.name)).toEqual(['home', 'Children', 'visitors', 'Switches and access points', 'Deleted groups'])
    expect(new Set(partsOf(Array(7).fill(groups[0])).map((p) => p.colour)).size).toBe(9)
    expect([partIn(parts, '1'), partIn(parts, '9'), partIn(parts, null), partIn(parts, 'infrastructure')]).toEqual(['1', DELETED, DELETED, 'infrastructure'])
  })
})
