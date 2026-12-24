// What a live chart draws from (#386): the traffic counted in each stretch of time, from the history
// the appliance gives (`TrafficHistory`), and every live reading after it. Plain logic, no React.
//
// It has a lane for each access group in the whole home's, and one, `ONLY`, for a device, a group or a
// port. Bytes are kept as running totals, so what was carried between any two moments is a subtraction.
import type { Schemas } from '../api/client'

/** The one lane of a device, a group or a port. */
export const ONLY = 'only'
/** The lane of the access groups since deleted, together. */
export const DELETED = 'deleted'

/** One live reading, of what the chart is of: what each lane carried in the `seconds` before `at`. */
export type Reading = { at: number; seconds: number; bytes: { lane: string; received: number; sent: number }[] }

/** What one lane carried in a stretch of time, in bits per second: on average, and the highest received at. */
export type Speeds = { received: number; sent: number; highest: number }

/** In seconds. */
export const MINUTE = 60

/** How far apart two moments may be and still be the same one, in seconds: clocks are read in fractions. */
const SAME = 0.5
/** A slice with more stretches in it than this takes its highest speed from its two halves. */
const SCANNED = 16

type Lane = { received: number[]; sent: number[]; highest: number[] }

export class Recording {
  private starts: number[] = []
  private ends: number[] = []
  private lanes = new Map<string, Lane>()
  /** The slices that are over, which never change (`slice`). */
  private over = new Map<number, Speeds[]>()
  /** The times around a moment that are over (`around`). */
  private arounds = new Map<number, Speeds[]>()

  /** `byGroup`: the whole home's history, a lane for each access group. */
  constructor(history: Pick<Schemas['TrafficHistory'], 'starts' | 'seconds' | 'series'>, byGroup: boolean) {
    const { starts, seconds } = history
    this.starts = [...starts]
    this.ends = starts.map((s, n) => s + seconds[n])
    for (const { group, received_bytes, sent_bytes, peak_received_bps } of history.series) {
      const lane = this.lane(byGroup ? (group ?? DELETED) : ONLY)
      starts.forEach((_, n) => {
        lane.received[n + 1] = lane.received[n] + received_bytes[n]
        lane.sent[n + 1] = lane.sent[n] + sent_bytes[n]
        lane.highest[n] = Math.max(peak_received_bps[n], speed(received_bytes[n], seconds[n]))
      })
    }
  }

  /** The lanes there are, in the order their speeds come in (`slice`). */
  get names(): string[] {
    return [...this.lanes.keys()]
  }

  /** When the first stretch starts; `undefined` while nothing is counted. */
  get start(): number | undefined {
    return this.starts[0]
  }

  /** When the last one ends. */
  get end(): number | undefined {
    return this.ends.at(-1)
  }

  /** How many seconds long the stretch around `t` is. */
  length(t: number): number {
    const n = this.at(t)
    return this.ends[n] - this.starts[n]
  }

  /** How a reading goes with what is here: already in it, right after its end, before that, or later with a gap between. */
  place(reading: Reading): 'known' | 'next' | 'before' | 'later' {
    const end = this.end
    if (end === undefined) return 'next'
    if (Math.abs(reading.at - end) < SAME && reading.at - reading.seconds < end - SAME) return 'known'
    if (Math.abs(reading.at - reading.seconds - end) <= SAME && reading.at > end) return 'next'
    return reading.at <= end ? 'before' : 'later'
  }

  /** Puts a reading after everything here. */
  add(reading: Reading) {
    const start = this.place(reading) === 'next' ? (this.end ?? reading.at - reading.seconds) : Math.max(reading.at - reading.seconds, this.end ?? 0)
    if (reading.at <= start) return
    for (const { lane } of reading.bytes) this.lane(lane)
    const n = this.starts.push(start) - 1
    this.ends.push(reading.at)
    for (const [name, lane] of this.lanes) {
      const { received = 0, sent = 0 } = reading.bytes.find((b) => b.lane === name) ?? {}
      lane.received.push(lane.received[n] + received)
      lane.sent.push(lane.sent[n] + sent)
      lane.highest.push(speed(received, reading.at - start))
    }
  }

  /** How fast each lane was at `t`: the stretch it is in, or the last one before it. */
  speeds(t: number): Speeds[] {
    const n = this.at(t)
    const seconds = this.ends[n] - this.starts[n]
    return [...this.lanes.values()].map((l) =>
      this.ends.length ? { received: speed(l.received[n + 1] - l.received[n], seconds), sent: speed(l.sent[n + 1] - l.sent[n], seconds), highest: l.highest[n] } : { received: 0, sent: 0, highest: 0 },
    )
  }

  /** Whether each lane carried anything between two moments, either way. */
  carried(from: number, until: number): boolean[] {
    return [...this.lanes.values()].map((l) => this.starts.length > 0 && [l.received, l.sent].some((sums) => this.total(sums, until) > this.total(sums, from)))
  }

  /**
   * How fast each lane was in slice `i` of those 2^k seconds long, counted from 1970: always cut at the
   * same moments, so once one is over its speeds never change, and nothing moves up or down because
   * the chart scrolls. Of one still going on, its part until `now`.
   */
  slice(k: number, i: number, now: number): Speeds[] {
    const key = k * 1e10 + i
    const kept = this.over.get(key)
    if (kept) return kept
    const z = 2 ** k
    const last = this.end ?? 0
    const from = Math.max(i * z, this.start ?? 0)
    const until = Math.min((i + 1) * z, Math.max(now, i * z + 1), last)
    // Nothing is counted there yet: as it was last.
    if (until <= from) return this.speeds(last)
    const [a, b] = this.within(from, until)
    const halves = b - a > SCANNED ? [2 * i, 2 * i + 1].filter((j) => (j * z) / 2 < until && ((j + 1) * z) / 2 > from).map((j) => this.slice(k - 1, j, now)) : undefined
    const speeds = this.average(from, until, (l, lane) => (halves ? Math.max(...halves.map((h) => h[lane].highest)) : Math.max(0, ...l.highest.slice(a, b + 1))))
    if ((i + 1) * z <= Math.min(now, last)) this.over.set(key, speeds)
    return speeds
  }

  /**
   * How fast each lane was in the `seconds` around `middle`, or their part until `now`. Asked at the
   * middles of slices, it never changes once it is over either, and goes evenly from one to the next.
   */
  around(middle: number, seconds: number, now: number): Speeds[] {
    const key = middle * 1000 + seconds
    const kept = this.arounds.get(key)
    if (kept) return kept
    const last = this.end ?? 0
    const from = Math.max(middle - seconds / 2, this.start ?? 0)
    const until = Math.min(middle + seconds / 2, now, last)
    if (until <= from) return this.speeds(last)
    const [a, b] = this.within(from, until)
    const speeds = this.average(from, until, (l) => Math.max(0, ...l.highest.slice(a, b + 1)))
    if (middle + seconds / 2 <= Math.min(now, last)) this.arounds.set(key, speeds)
    return speeds
  }

  /** The first and the last stretch with anything of the time between two moments. */
  private within(from: number, until: number): [number, number] {
    const a = this.at(from)
    // The last to start by then may have ended: nothing was counted from there.
    return [a + (this.ends[a] <= from ? 1 : 0), this.at(until - 1e-6)]
  }

  /** How fast each lane was between two moments, with the highest as `highest` says. */
  private average(from: number, until: number, highest: (lane: Lane, n: number) => number): Speeds[] {
    return [...this.lanes.values()].map((l, n) => {
      const received = speed(this.total(l.received, until) - this.total(l.received, from), until - from)
      const sent = speed(this.total(l.sent, until) - this.total(l.sent, from), until - from)
      return { received, sent, highest: Math.max(highest(l, n), received) }
    })
  }

  /** The bytes of a lane until `t`. */
  private total(sums: number[], t: number): number {
    const n = this.at(t)
    const part = Math.min(Math.max(t - this.starts[n], 0) / (this.ends[n] - this.starts[n]), 1)
    return sums[n] + part * (sums[n + 1] - sums[n])
  }

  /** Which stretch `t` is in: the last that starts by then, or the first. */
  private at(t: number): number {
    let [a, b] = [0, this.starts.length - 1]
    while (a < b) {
      const middle = (a + b + 1) >> 1
      if (this.starts[middle] <= t) a = middle
      else b = middle - 1
    }
    return a
  }

  /** The lane with this name, made with nothing carried so far when there is none. */
  private lane(name: string): Lane {
    const there = this.lanes.get(name)
    if (there) return there
    const lane: Lane = { received: Array(this.starts.length + 1).fill(0), sent: Array(this.starts.length + 1).fill(0), highest: Array(this.starts.length).fill(0) }
    this.lanes.set(name, lane)
    // Every slice has a lane more from now on.
    this.over.clear()
    this.arounds.clear()
    return lane
  }
}

/** Bits per second. */
const speed = (bytes: number, seconds: number) => (seconds > 0 ? (bytes * 8) / seconds : 0)
