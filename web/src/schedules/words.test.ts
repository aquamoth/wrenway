import { describe, expect, it } from 'vitest'
import type { Block, Day, Schedule } from '../api/client'
import { days, doing, hours, when } from './words'

describe('a moment as the clocks at home show it', () => {
  it('reads its own day and time, whatever its offset', () => {
    expect(when('2030-01-07T21:00:00-05:00')).toBe('Mon 21:00')
    expect(when('2030-01-13T07:30:00+09:00')).toBe('Sun 07:30')
  })
})

describe("a block's days", () => {
  const read = (...chosen: Day[]) => days(chosen)

  it('names the usual sets', () => {
    expect(read('monday', 'tuesday', 'wednesday', 'thursday', 'friday', 'saturday', 'sunday')).toBe('Every day')
    expect(read('friday', 'monday', 'tuesday', 'wednesday', 'thursday')).toBe('Weekdays')
    expect(read('sunday', 'saturday')).toBe('Weekends')
  })

  it('reads a run of three or more days as a range, over the end of the week too', () => {
    expect(read('tuesday', 'wednesday', 'thursday')).toBe('Tue–Thu')
    expect(read('sunday', 'monday', 'tuesday', 'wednesday', 'thursday')).toBe('Sun–Thu')
  })

  it('lists anything else, Monday first', () => {
    expect(read('wednesday', 'monday')).toBe('Mon, Wed')
    expect(read('saturday', 'monday', 'tuesday')).toBe('Mon, Tue, Sat')
  })
})

describe('what a schedule is doing', () => {
  const block = (start: string, end: string, scheduled = start): Block => ({ schedule: '1', start, end, scheduled_start: scheduled })
  const schedule = (status: Partial<Schedule['status']>, active = true): Schedule => ({
    id: '1',
    spec: { name: 'Bedtime', groups: ['home'], blocks: [{ days: ['monday'], start: '21:00', end: '07:00' }], active },
    status: { overrides: [], ...status },
  })

  it('says it is deactivated before anything else', () => {
    expect(doing(schedule({ running: block('2030-01-07T21:00:00+00:00', '2030-01-08T07:00:00+00:00') }, false))).toBe('Deactivated')
  })

  it('says until when a running block runs', () => {
    expect(doing(schedule({ running: block('2030-01-07T21:00:00+00:00', '2030-01-08T07:00:00+00:00') }))).toBe('Running until Tue 07:00')
  })

  it('says when the next block starts, and that it was delayed', () => {
    expect(doing(schedule({ next: block('2030-01-07T21:00:00+00:00', '2030-01-08T07:00:00+00:00') }))).toBe('Next Mon 21:00')
    expect(doing(schedule({ next: block('2030-01-07T21:30:00+00:00', '2030-01-08T07:00:00+00:00', '2030-01-07T21:00:00+00:00') }))).toBe('Next Mon 21:30 (delayed)')
  })

  it('says nothing with nothing coming up', () => {
    expect(doing(schedule({}))).toBe('')
  })

  it("reads a block's hours", () => {
    expect(hours({ days: [], start: '21:00', end: '07:00' })).toBe('21:00–07:00')
  })
})
