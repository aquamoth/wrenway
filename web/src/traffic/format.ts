// How an amount of traffic and the time it was used in read (#387). Plain logic, no React. Dates are
// the appliance's, days at home whatever zone the browser is in, so they are only ever counted in UTC.
import type { Schemas } from '../api/client'

/** How long the figures are of, of traffic or of sites. */
export type Period = Schemas['UsagePeriod'] | Schemas['SitesPeriod']

/** An amount of bytes, as precise as it is small: "0", "<0.1 MB", "0.4 MB", "82 MB", "4.6 GB", "71 GB", "1.3 TB". */
export function bytesText(bytes: number): string {
  if (!bytes) return '0'
  if (bytes < 1e5) return '<0.1 MB'
  const [per, unit] = bytes < 999.5e6 ? [1e6, 'MB'] : bytes < 999.5e9 ? [1e9, 'GB'] : [1e12, 'TB']
  const value = bytes / per
  return `${value < 9.95 || unit === 'TB' ? trimmed(value) : Math.round(value)} ${unit}`
}

/** One decimal, unless it is naught. */
const trimmed = (value: number) => value.toFixed(1).replace(/\.0$/, '')

const MONTHS = ['January', 'February', 'March', 'April', 'May', 'June', 'July', 'August', 'September', 'October', 'November', 'December']
export const WEEKDAYS = ['Monday', 'Tuesday', 'Wednesday', 'Thursday', 'Friday', 'Saturday', 'Sunday']

const utc = (date: string) => new Date(`${date}T00:00:00Z`)
const iso = (date: Date) => date.toISOString().slice(0, 10)

/** The day `days` after `date`. */
export function addDays(date: string, days: number): string {
  const to = utc(date)
  to.setUTCDate(to.getUTCDate() + days)
  return iso(to)
}

/** The first day of the month `months` after the one `date` is in. */
export function addMonths(date: string, months: number): string {
  const to = utc(date)
  to.setUTCDate(1)
  to.setUTCMonth(to.getUTCMonth() + months)
  return iso(to)
}

const monthOf = (date: string) => MONTHS[utc(date).getUTCMonth()]
export const dayOfMonth = (date: string) => utc(date).getUTCDate()

/** The Monday of the week `date` is in. */
export const mondayOf = (date: string) => addDays(date, -((utc(date).getUTCDay() + 6) % 7))

/** A period's name, by its first day: "Thu 24 Dec 2026", "21–27 Dec 2026", "30 Nov – 6 Dec 2026", "December 2026" or "2026". */
export function periodName(period: Period, from: string): string {
  const year = from.slice(0, 4)
  if (period === 'year') return year
  if (period === 'week') {
    const last = addDays(from, 6)
    const [first, end] = [from, last].map((day) => `${dayOfMonth(day)} ${monthOf(day).slice(0, 3)}`)
    return last.slice(0, 7) === from.slice(0, 7) ? `${dayOfMonth(from)}–${end} ${year}` : `${first} – ${end} ${last.slice(0, 4)}`
  }
  if (period === 'month') return `${monthOf(from)} ${year}`
  return `${WEEKDAYS[(utc(from).getUTCDay() + 6) % 7].slice(0, 3)} ${dayOfMonth(from)} ${monthOf(from).slice(0, 3)} ${year}`
}

/** "in December", for a month; "in 2026", for a year. */
export const usualWeekOf = (from: string, until: string): string => (addMonths(from, 1) === until ? monthOf(from) : from.slice(0, 4))

/** A month's short name, by its place in the year. */
export const monthShort = (month: number) => MONTHS[month].slice(0, 3)

/** An hour of the day, from 0: "20:00–21:00". */
export const hourName = (hour: number) => `${two(hour)}:00–${two(hour + 1)}:00`
export const two = (n: number) => String(n).padStart(2, '0')
