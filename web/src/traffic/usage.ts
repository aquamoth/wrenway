// What the usage page shows, worked out from what the appliance answers (`Usage`, #387). Plain logic,
// no React: the appliance counts and compares; this only picks and words it.
import type { Schemas } from '../api/client'
import { speedIn, type TrafficUnit } from '../ui/trafficUnit'
import { addDays, addMonths, dayOfMonth, hourName, mondayOf, monthShort, periodName, two, usualWeekOf, WEEKDAYS, type Period as AnyPeriod } from './format'
import { partIn, type Part } from './groups'

export type Usage = Schemas['Usage']
export type Period = Schemas['UsagePeriod']
export type Way = 'Total' | 'Download' | 'Upload'
export const WAYS: readonly Way[] = ['Total', 'Download', 'Upload']
export const PERIODS = { Day: 'day', Month: 'month', Year: 'year' } as const satisfies Record<string, Period>
export type PeriodName = keyof typeof PERIODS

/** The bytes of an amount, one way or both. */
export function bytesOf(way: Way, amount: { received_bytes: number; sent_bytes: number }): number {
  return (way === 'Upload' ? 0 : amount.received_bytes) + (way === 'Download' ? 0 : amount.sent_bytes)
}

/** What is asked for: which period, and a day in it; today's without one. */
export type Asked<P extends AnyPeriod = Period> = { period: P; date?: string }

/** The first day of the period `date` is in, and of the one after it. */
const firstDay = (period: AnyPeriod, date: string) => ({ day: () => date, week: () => mondayOf(date), month: () => addMonths(date, 0), year: () => `${date.slice(0, 4)}-01-01` })[period]()
const nextFirst = (period: AnyPeriod, date: string) => {
  const from = firstDay(period, date)
  return { day: () => addDays(from, 1), week: () => addDays(from, 7), month: () => addMonths(from, 1), year: () => addMonths(from, 12) }[period]()
}

/** The latest day an answer tells has begun: while its period goes on, today, or of a year this month's first; else the day after it. */
export const latestDay = (usage: Usage): string => (usage.so_far ? (usage.bars.at(-1)?.from.slice(0, 10) ?? usage.from) : usage.until)

/**
 * The first days of the period before and the one after what was last asked for, which the
 * appliance may not have answered yet; none before the counting started, nor after `today`, the latest
 * day known to have begun. And whether what was asked for still goes on.
 */
export function steps(asked: Asked<AnyPeriod>, today: string, countedSince?: string | null): { earlier?: string; later?: string; now: boolean } {
  const from = firstDay(asked.period, asked.date ?? today)
  const next = nextFirst(asked.period, from)
  return { earlier: countedSince && countedSince < from ? firstDay(asked.period, addDays(from, -1)) : undefined, later: countedSince && next <= today ? next : undefined, now: from <= today && today < next }
}

/** How it compares with the period before, up to the same time while this one goes on: "+7 % against November so far", "12× November", "Same as November". */
export function comparison(usage: Usage, way: Way): string | undefined {
  const before = usage.before && bytesOf(way, usage.before)
  if (!before) return undefined
  const times = bytesOf(way, usage.total) / before
  // Next to nothing before: there is nothing to compare with.
  if (times > 100) return undefined
  const last = addDays(usage.from, -1)
  const than = { day: usage.so_far ? 'yesterday' : 'the day before', month: periodName('month', last).split(' ')[0], year: periodName('year', last) }[usage.period]
  const change = Math.round(100 * (times - 1))
  const how = times >= 10 ? `${Math.round(times)}×` : change === 0 ? 'Same as' : `${change < 0 ? '−' : '+'}${Math.abs(change)} % against`
  return `${how} ${than}${usage.so_far ? ' so far' : ''}`
}

/** The highest speed in the period, each way: "Highest 240 Mbit/s down, 35 Mbit/s up". */
export function highest(usage: Usage, way: Way, unit: TrafficUnit): string {
  const most = (of: (bar: Usage['bars'][number]) => number) => `${speedIn(Math.max(0, ...usage.bars.map(of)), unit)} ${unit}`
  const down = most((b) => b.peak_received_bps)
  const up = most((b) => b.peak_sent_bps)
  return way === 'Total' ? `Highest ${down} down, ${up} up` : `Highest ${way === 'Download' ? down : up}`
}

/** One bar: its label under the axis, its name, what of it each part used, and the day that is in it when it opens into a period of its own. */
export type Bar = { label: string; name: string; parts: number[]; opens?: string }

/** The bars of a period, one for each of its hours, days or months: those that haven't begun have only a label. */
export function barsOf(usage: Usage, way: Way, parts: Part[]): Bar[] {
  const { period, from, until, bars } = usage
  // Each moment is as the clocks at home show it, so a day with an hour more or less says the right ones;
  // the hours that haven't begun go on from the last.
  const clock = (bar: Usage['bars'][number]) => Number(bar.from.slice(11, 13))
  const last = bars.length ? clock(bars[bars.length - 1]) : -1
  const count = period === 'year' ? 12 : period === 'month' ? dayOfMonth(addDays(until, -1)) : bars.length + 23 - last
  return Array.from({ length: count }, (_, n) => {
    const bar = bars[n]
    const hour = bar ? clock(bar) : last + 1 + n - bars.length
    const day = period === 'year' ? `${from.slice(0, 4)}-${two(n + 1)}-01` : addDays(from, period === 'month' ? n : 0)
    const label = period === 'year' ? monthShort(n) : period === 'month' ? String(n + 1) : two(hour)
    const name = period === 'year' ? periodName('month', day) : period === 'month' ? periodName('day', day) : hourName(hour)
    if (!bar) return { label, name, parts: [] }
    const using = parts.map(({ key }) => bar.parts.reduce((sum, p) => sum + (parts.length === 1 || partIn(parts, p.group) === key ? bytesOf(way, p) : 0), 0))
    const going = usage.so_far && n === bars.length - 1
    return { label, name: going ? `${name} so far` : name, parts: using, opens: period === 'day' ? undefined : day }
  })
}

/** Which bars have their label under the axis, where not all have room. */
export function labelled(period: Period, n: number, narrow: boolean): boolean {
  if (period === 'year') return true
  if (period === 'month') return !narrow || n === 0 || (n + 1) % 5 === 0
  return n % (narrow ? 6 : 3) === 0
}

/** The next round number from `most` up: the top of the axis. */
export function roundUp(most: number): number {
  const ten = 10 ** Math.floor(Math.log10(Math.max(most, 1)))
  return [1, 2, 3, 4, 5, 6, 8, 10].find((k) => k * ten >= most * 0.9999)! * ten
}

/** A usual week, one way or both: each day of the week in its hours, each hour whichever the day, and each whole day; `null` for what isn't counted yet. */
export type Week = { title: string; hours: (number | null)[][]; byHour: (number | null)[]; byDay: (number | null)[] }

export function weekOf({ usual_week: week }: Usage, way: Way): Week {
  const field = ({ Total: 'total_bytes', Download: 'received_bytes', Upload: 'sent_bytes' } as const)[way]
  const bytes = (amount?: Schemas['UsualAmount'] | null) => amount?.[field] ?? null
  return {
    title: `A usual week in ${usualWeekOf(week.from, week.until)}`,
    hours: week.hours.map((day) => day.map(bytes)),
    byHour: week.by_hour.map(bytes),
    byDay: week.by_weekday.map(bytes),
  }
}

/** What a cell of the week is, by its row and column: a row of usual hours first, then a row for each day, whose last column is the whole day. */
export function cellName(row: number, column: number): string {
  if (row === 0) return `A usual day, ${hourName(column)}`
  if (column === 24) return `A usual ${WEEKDAYS[row - 1]}`
  return `${WEEKDAYS[row - 1]}s, ${hourName(column)}`
}
