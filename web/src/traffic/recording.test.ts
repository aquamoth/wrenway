import { describe, expect, it } from 'vitest'
import { DELETED, ONLY, Recording, type Reading } from './recording'

const START = 1_900_000_000

/** A history of `rates` (bytes a second received; a tenth of it sent), each for `seconds`, one after another from START. */
function history(seconds: number, rates: number[], group: string | null = null) {
  return {
    starts: rates.map((_, n) => START + n * seconds),
    seconds: rates.map(() => seconds),
    series: [{ group, received_bytes: rates.map((r) => r * seconds), sent_bytes: rates.map((r) => (r * seconds) / 10), peak_received_bps: rates.map((r) => r * 16), peak_sent_bps: rates.map(() => 0) }],
  }
}
const reading = (at: number, seconds: number, received: number, lane = ONLY): Reading => ({ at, seconds, bytes: [{ lane, received, sent: 0 }] })

describe('a recording', () => {
  it('goes on with readings that follow, knows one it has, and tells one that leaves a gap or comes before', () => {
    const recording = new Recording(history(10, [100, 100]), false)
    const end = START + 20
    expect(recording.place(reading(end, 10, 0))).toBe('known')
    expect(recording.place(reading(end - 10, 10, 0))).toBe('before')
    expect(recording.place(reading(end + 1.02, 1, 0))).toBe('next')
    expect(recording.place(reading(end + 30, 1, 0))).toBe('later')
    recording.add(reading(end + 1.02, 1, 51_000))
    expect(recording.end).toBe(end + 1.02)
    // From its end to the reading's: 1.02 seconds.
    expect(recording.speeds(end + 1)[0].received).toBeCloseTo(400_000, 0)
  })

  it('gives a slice the average of what is in it, and the highest speed', () => {
    const recording = new Recording(history(1, Array.from({ length: 64 }, (_, n) => n)), false)
    // The 16 seconds from START + n·16, wherever they are cut.
    const first = Math.ceil(START / 16)
    const from = first * 16 - START
    const [slice] = recording.slice(4, first, START + 64)
    expect(slice.received).toBeCloseTo((from + 7.5) * 8)
    expect(slice.sent).toBeCloseTo((from + 7.5) * 0.8)
    expect(slice.highest).toBe((from + 15) * 16)
  })

  it('never changes a slice once it is over, whatever comes after it', () => {
    const rates = Array.from({ length: 200 }, (_, n) => (n * 7919) % 1000)
    const recording = new Recording(history(1, rates), false)
    const now = START + 200
    const slices = [0, 1, 3, 5].map((k) => [k, Math.floor(now / 2 ** k) - 1] as const)
    const was = slices.map(([k, i]) => structuredClone(recording.slice(k, i, now)))
    for (let n = 1; n <= 300; n++) recording.add(reading(now + n, 1, (n * 104_729) % 5000))
    expect(slices.map(([k, i]) => recording.slice(k, i, now + 300))).toEqual(was)
    // Nor does one read again from the start.
    const again = new Recording(history(1, rates), false)
    expect(slices.map(([k, i]) => again.slice(k, i, now + 99))).toEqual(was)
  })

  it('has a lane for each group, one that starts later with nothing before, and the deleted ones together', () => {
    const recording = new Recording(history(10, [100], null), true)
    expect(recording.names).toEqual([DELETED])
    recording.add(reading(START + 20, 10, 5000, 'home'))
    expect(recording.names).toEqual([DELETED, 'home'])
    expect(recording.speeds(START + 5).map((s) => s.received)).toEqual([800, 0])
    expect(recording.speeds(START + 15).map((s) => s.received)).toEqual([0, 4000])
  })

  it('counts nothing in a gap', () => {
    const recording = new Recording(history(10, [100]), false)
    recording.add(reading(START + 100, 10, 1000))
    const k = 3
    const inside = Math.floor((START + 50) / 8)
    expect(recording.slice(k, inside, START + 100)[0].received).toBe(0)
  })

  it('has no highest speed in a gap, nor that from before it in what comes after', () => {
    const recording = new Recording(history(10, [100]), false)
    recording.add(reading(START + 100, 10, 1000))
    const highest = (k: number, t: number) => recording.slice(k, Math.floor(t / 2 ** k), START + 100)[0].highest
    expect(highest(3, START + 5)).toBe(1600)
    expect(highest(3, START + 50)).toBe(0)
    // From in the gap to its end.
    expect(highest(5, START + 95)).toBe(800)
  })

  it('is empty until something is counted', () => {
    const recording = new Recording({ starts: [], seconds: [], series: [{ group: null, received_bytes: [], sent_bytes: [], peak_received_bps: [], peak_sent_bps: [] }] }, false)
    expect(recording.end).toBeUndefined()
    expect(recording.speeds(START)).toEqual([{ received: 0, sent: 0, highest: 0 }])
    expect(recording.place(reading(START, 10, 1))).toBe('next')
    recording.add(reading(START, 10, 1000))
    expect(recording.start).toBe(START - 10)
  })
})
