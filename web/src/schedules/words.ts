// How a schedule's times and days read. The appliance works out every block and gives each moment as
// the clocks at home show it (`2030-01-07T21:00:00-05:00`), so the page shows that day and time as
// they are, whatever zone the browser is in, and never compares it with the browser's own clock.
import type { BlockSpec, Day, Schedule } from '../api/client'

/** The days of the week, Monday first, as the appliance names them. */
export const WEEK: Day[] = ['monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday']

/** Each day's words: its name, its short name in lists and times, and its letter on the day buttons. */
export const DAY: Record<Day, { name: string; short: string; letter: string }> = {
  monday: { name: 'Monday', short: 'Mon', letter: 'M' },
  tuesday: { name: 'Tuesday', short: 'Tue', letter: 'T' },
  wednesday: { name: 'Wednesday', short: 'Wed', letter: 'W' },
  thursday: { name: 'Thursday', short: 'Thu', letter: 'T' },
  friday: { name: 'Friday', short: 'Fri', letter: 'F' },
  saturday: { name: 'Saturday', short: 'Sat', letter: 'S' },
  sunday: { name: 'Sunday', short: 'Sun', letter: 'S' },
}

/** A moment from the appliance as its day and time on the wall at home: "Mon 21:00". */
export function when(moment: string): string {
  const [date, time] = moment.split('T')
  const [year, month, day] = date.split('-').map(Number)
  // getUTCDay counts from Sunday.
  const weekday = WEEK[(new Date(Date.UTC(year, month - 1, day)).getUTCDay() + 6) % 7]
  return `${DAY[weekday].short} ${time.slice(0, 5)}`
}

/** A block's hours: "21:00–07:00". */
export const hours = (block: BlockSpec) => `${block.start}–${block.end}`

/** A block's days in a few words: "Every day", "Weekdays", "Weekends", "Sun–Thu" or "Mon, Wed". */
export function days(chosen: Day[]): string {
  const set = WEEK.filter((d) => chosen.includes(d))
  const is = (names: Day[]) => set.length === names.length && names.every((d) => set.includes(d))
  if (set.length === 7) return 'Every day'
  if (is(WEEK.slice(0, 5))) return 'Weekdays'
  if (is(WEEK.slice(5))) return 'Weekends'
  // A run of three or more days in a row, over the end of the week too, such as Sunday to Thursday.
  for (let first = 0; set.length >= 3 && first < 7; first++) {
    const run = set.map((_, i) => WEEK[(first + i) % 7])
    if (is(run)) return `${DAY[run[0]].short}–${DAY[run[run.length - 1]].short}`
  }
  return set.map((d) => DAY[d].short).join(', ')
}

/**
 * What a schedule is doing, in a few words: "Running until Tue 07:00", "Next Mon 21:00" or "Deactivated".
 * A next block that an override delayed says so: "Next Mon 21:30 (delayed)".
 */
export function doing(schedule: Schedule): string {
  const { running, next } = schedule.status
  if (!schedule.spec.active) return 'Deactivated'
  if (running) return `Running until ${when(running.end)}`
  if (next) return `Next ${when(next.start)}${next.start !== next.scheduled_start ? ' (delayed)' : ''}`
  return ''
}
