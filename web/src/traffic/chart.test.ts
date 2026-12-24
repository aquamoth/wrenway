import { describe, expect, it } from 'vitest'
import { ago, EDGE, paceOf, points, RANGES, speedScale, speedTicks, stackPaths, timeScale, timeTicks, topOf, type Point, type Range } from './chart'
import { Recording } from './recording'

const START = 1_900_000_000
const WIDTH = 700
/** How long ago the right edge of a chart is. */
const lateOf = (range: Range) => paceOf(RANGES[range]).late

/** An hour of 5-minute stretches, ten minutes of 10 seconds, then a second each or as long as `lengths` says, all uneven. */
function recorded(live: number, lengths = [1]) {
  const seconds = [...Array(12).fill(300), ...Array(60).fill(10), ...Array.from({ length: live }, (_, n) => lengths[n % lengths.length])]
  let at = START
  const starts = seconds.map((s) => (at += s) - s)
  const bytes = seconds.map((s, n) => ((n * 7919) % 1000) * 1000 * s)
  return new Recording({ starts, seconds, series: [{ group: null, received_bytes: bytes, sent_bytes: bytes, peak_received_bps: seconds.map(() => 0), peak_sent_bps: seconds.map(() => 0) }] }, false)
}
/** The height of a line at `x`. */
function heightAt(all: Point[], x: number, what: 'received' | 'highest' = 'received') {
  const n = all.findIndex((p) => p.x >= x)
  const [a, b] = [all[n - 1], all[n]]
  return a.drawn[0][what] + ((b.drawn[0][what] - a.drawn[0][what]) * (x - a.x)) / (b.x - a.x || 1)
}

describe("the live chart's points", () => {
  it('go from the oldest to now, and on past the right edge', () => {
    const recording = recorded(120)
    const now = recording.end! - 2
    const all = points(recording, now, timeScale(WIDTH, RANGES['10 min']), RANGES['10 min'])
    expect(all.map((p) => p.x)).toEqual(all.map((p) => p.x).sort((a, b) => a - b))
    expect(all[all.length - 1].x).toBeGreaterThan(WIDTH - EDGE.right)
    expect(all.length).toBeGreaterThan(50)
    // Nothing from before the counting started.
    expect(Math.max(...all.map((p) => p.age))).toBeLessThan(now - START)
  })

  it('never bounce: a moment glides along as it ages, without a jump from one frame to the next', () => {
    const recording = recorded(300)
    const begin = recording.end! - 62
    for (const range of ['10 min', 'Day', 'Year'] as const) {
      const edge = lateOf(range)
      const x = timeScale(WIDTH, RANGES[range])
      const was = new Map<number, number>()
      for (let now = begin; now < begin + 60; now += 1 / 30) {
        const all = points(recording, now, x, RANGES[range])
        for (const age of [1, 4, 15, 60, 250, 500]) {
          if (now - begin + age < edge) continue
          const height = heightAt(all, x(now - begin + age - edge))
          // Of up to 8 Mbit/s: less than a pixel or two in a frame.
          if (was.has(age)) expect(Math.abs(height - was.get(age)!)).toBeLessThan(400_000)
          was.set(age, height)
        }
      }
    }
  })

  it('are a second apart lately, and never jump, though readings are a little longer than that', () => {
    const recording = recorded(100, [1.001, 1.002, 1, 1.3, 1.001, 1.1, 1])
    const begin = recording.end! - 62
    const x = timeScale(WIDTH, RANGES['10 min'])
    const was = new Map<number, number>()
    for (let now = begin; now < begin + 60; now += 1 / 30) {
      const all = points(recording, now, x, RANGES['10 min'])
      const ages = all.map((p) => p.age).filter((age) => age > 0 && age < 8)
      ages.slice(1).forEach((age, n) => expect(ages[n] - age).toBeCloseTo(1, 6))
      for (let moment = Math.ceil(now - 10); moment < now - 0.2; moment++) {
        const height = heightAt(all, x(now - moment))
        if (was.has(moment)) expect(Math.abs(height - was.get(moment)!)).toBeLessThan(400_000)
        was.set(moment, height)
      }
    }
  })

  it.each([1, 3, 10])('never jump at their newest end with a reading every %i s, a little more or less', (every) => {
    const recording = recorded(Math.ceil(200 / every), [every - 0.001, every + 0.002])
    const x = timeScale(390, RANGES['10 min'])
    const y = speedScale(170, 10e6)
    const begin = recording.end! - 60
    const was = new Map<number, number>()
    for (let now = begin; now < begin + 60 - every - 1; now += 1 / 60) {
      const all = points(recording, now, x, RANGES['10 min'])
      for (let moment = Math.ceil(now - 12); moment < now - every / 4; moment += 0.5) {
        const height = y(heightAt(all, x(now - moment)))
        if (was.has(moment)) expect(Math.abs(height - was.get(moment)!)).toBeLessThan(2)
        was.set(moment, height)
      }
    }
  })

  it.each([
    [1, 'Day', WIDTH],
    [1, 'Year', WIDTH],
    [1, 'Year', 390],
    [10, 'Day', WIDTH],
    [10, 'Year', 390],
  ] as const)('are the time around them, which never jumps, with a reading every %i s, for a %s %i pixels wide', (every, range, width) => {
    // Next to nothing, but for one reading every 90 seconds.
    const seconds = Array.from({ length: Math.ceil(1600 / every) }, (_, n) => every + (n % 2 ? 0.002 : -0.001))
    let at = START
    const starts = seconds.map((s) => (at += s) - s)
    const bytes = seconds.map((s, n) => (n % (90 / every) ? 1000 : 1_250_000) * s)
    const recording = new Recording({ starts, seconds, series: [{ group: null, received_bytes: bytes, sent_bytes: bytes, peak_received_bps: bytes.map(() => 0), peak_sent_bps: bytes.map(() => 0) }] }, false)
    const y = speedScale(250, 10e6)
    const x = timeScale(width, RANGES[range])
    const late = lateOf(range)
    const begin = recording.end! - 150
    const was = new Map<string, number>()
    // Measured in every frame, and asserted once: that many assertions take seconds.
    const most = { received: 0, highest: 0, spread: 0 }
    for (let now = begin; now < begin + 148; now += 1 / 30) {
      const all = points(recording, now, x, RANGES[range])
      for (let moment = Math.ceil((now - late - 72) / 5) * 5; moment < now - late; moment += 5) {
        for (const what of ['received', 'highest'] as const) {
          const height = y(heightAt(all, x(now - late - moment), what))
          const before = was.get(what + moment)
          if (before !== undefined) most[what] = Math.max(most[what], Math.abs(height - before))
          was.set(what + moment, height)
        }
      }
      for (const p of all) if (p.age > 0 && p.age < 70) most.spread = Math.max(most.spread, p.own[0].received)
    }
    expect(most.received).toBeLessThan(0.5)
    // The highest goes up and down like a wall, where a hair sideways is some pixels of height.
    expect(most.highest).toBeLessThan(6)
    // A reading is spread over its minute, or its five.
    expect(most.spread).toBeGreaterThan(100_000)
    expect(most.spread).toBeLessThan(2e6)
  })

  it.each(['Day', 'Year'].flatMap((range) => [260, 320, 390, 700].map((width) => [range, width] as [Range, number])))('neither sink and rise again nor the other way round, however slowly, in a %s %i pixels wide', (range, width) => {
    const y = speedScale(250, 50e6)
    const x = timeScale(width, RANGES[range])
    const { around, late } = paceOf(RANGES[range])
    // In minutes of the chart's own: a year's are five.
    const unit = around / 60
    let bounce = 0
    // Half a minute's download around the start of a slice of 2048 seconds, or five times that, and of all shorter ones.
    const start = Math.ceil(START / 8192) * 8192 - 200 * unit
    for (const from of [180, 200, 220, 240]) {
      const seconds = Array(400 * unit).fill(1)
      const bytes = seconds.map((_, n) => (n >= from * unit && n < (from + 30) * unit ? 5_000_000 : 5000))
      const recording = new Recording({ starts: seconds.map((_, n) => start + n), seconds, series: [{ group: null, received_bytes: bytes, sent_bytes: bytes, peak_received_bps: bytes, peak_sent_bps: bytes }] }, false)
      // Each moment's heights as it ages, the lowest and the highest within a hair sideways: a steep side is no bounce.
      const heights = new Map<number, [number, number][]>()
      for (let now = start + 230 * unit; now < start + 350 * unit; now += unit) {
        const all = points(recording, now, x, RANGES[range])
        for (let moment = Math.max(start + 160 * unit, now - late - 72 * unit); moment < now - late; moment += 2 * unit) {
          const at = x(now - late - moment)
          if (at > width - EDGE.right - 1.5) continue
          const near = [-1.5, -0.75, 0, 0.75, 1.5].map((aside) => y(heightAt(all, at + aside)))
          heights.set(moment, [...(heights.get(moment) ?? []), [Math.min(...near), Math.max(...near)]])
        }
      }
      expect(heights.size).toBeGreaterThan(30)
      const most = (of: [number, number][]) => Math.max(...of.map(([low]) => low))
      for (const seen of heights.values())
        for (const way of [seen, seen.map(([low, high]): [number, number] => [-high, -low])])
          way.forEach(([, high], n) => (bounce = Math.max(bounce, Math.min(most(way.slice(0, n + 1)), most(way.slice(n))) - high)))
    }
    expect(bounce).toBeLessThan(1)
  })

  it.each([260, 390, 700])('are as they stay once at the edge of a year %i pixels wide, and so is the one after it', (width) => {
    const [recording, over] = [recorded(3000), recorded(3000)]
    const x = timeScale(width, RANGES.Year)
    const { around } = paceOf(RANGES.Year)
    // What each slice ends up as, once everything is recorded.
    const end = recording.end!
    const final = new Set<number>()
    for (let k = 5; k <= 11; k++)
      for (let i = Math.floor((end - 3000) / 2 ** k); (i + 1) * 2 ** k <= end; i++)
        final.add((2 ** k < around ? over.around((i + 0.5) * 2 ** k, around, end) : over.slice(k, i, end))[0].received)
    const unfinished: number[] = []
    for (let now = end - 1800; now < end - 600; now++) {
      const all = points(recording, now, x, RANGES.Year)
      const past = all.findIndex((p) => p.x > width - EDGE.right)
      for (const p of all.slice(past - 3, past + 1)) if (!final.has(p.own[0].received)) unfinished.push(now)
    }
    expect(unfinished).toEqual([])
  })

  it.each(['10 min', 'Day', 'Year'] as const)('reach the right edge of %s, though the last readings were far apart', (range) => {
    for (const [long, then] of [[300, 0], [300, 20], [120, 0], [10, 0]]) {
      for (let by = 0; by < 300; by += 7) {
        const seconds = [...Array(12).fill(long), ...Array(then).fill(1)]
        let at = START + by
        const starts = seconds.map((s) => (at += s) - s)
        const recording = new Recording({ starts, seconds, series: [{ group: null, received_bytes: seconds, sent_bytes: seconds, peak_received_bps: seconds, peak_sent_bps: seconds }] }, false)
        const all = points(recording, at - 2, timeScale(WIDTH, RANGES[range]), RANGES[range])
        expect(all[all.length - 1].x).toBeGreaterThan(WIDTH - EDGE.right)
      }
    }
  })

  it('begin at once by the minute, though less than one is counted', () => {
    const recording = new Recording({ starts: [START, START + 10], seconds: [10, 10], series: [{ group: null, received_bytes: [1250, 1250], sent_bytes: [0, 0], peak_received_bps: [0, 0], peak_sent_bps: [0, 0] }] }, false)
    const all = points(recording, START + 20, timeScale(WIDTH, RANGES.Year), RANGES.Year)
    expect(all.length).toBeGreaterThan(1)
    for (const p of all) expect(p.own[0].received).toBeCloseTo(1000, 6)
  })

  it('are the same slices with the same speeds a moment later', () => {
    const recording = recorded(60)
    const x = timeScale(WIDTH, RANGES['10 min'])
    const now = recording.end! - 10
    const own = (at: number) => new Map(points(recording, at, x, RANGES['10 min']).filter((p) => p.age > 5).map((p) => [Math.round((at - p.age) * 100), p.own[0].received]))
    const [a, b] = [own(now), own(now + 0.5)]
    const both = [...a.keys()].filter((k) => b.has(k))
    expect(both.length).toBeGreaterThan(50)
    for (const k of both) expect(b.get(k)).toBeCloseTo(a.get(k)!, 6)
  })

  it('open no slice into halves the figures have no detail for', () => {
    const recording = new Recording({ starts: [START], seconds: [3600], series: [{ group: null, received_bytes: [3600], sent_bytes: [0], peak_received_bps: [8], peak_sent_bps: [0] }] }, false)
    const all = points(recording, START + 3600, timeScale(WIDTH, RANGES['10 min']), RANGES['10 min'])
    expect(all.length).toBeLessThan(4)
    expect(all.every((p) => Math.abs(p.own[0].received - 8) < 1e-6)).toBe(true)
  })
})

describe('the axes', () => {
  it('go from now at the right to the whole range at the left', () => {
    const x = timeScale(WIDTH, RANGES.Year)
    expect(x(0)).toBe(WIDTH - EDGE.right)
    expect(x(RANGES.Year)).toBeCloseTo(EDGE.left)
  })

  it('give the first day of a year as much room as the first ten minutes of a day', () => {
    const room = (range: Range, age: number) => (WIDTH - EDGE.right - timeScale(WIDTH, RANGES[range])(age)) / (WIDTH - EDGE.left - EDGE.right)
    expect(room('Day', 600)).toBeCloseTo(0.33, 2)
    expect(room('Year', 86400)).toBeCloseTo(0.33, 2)
  })

  it('label the times there is room for', () => {
    const labels = (width: number) => timeTicks(width, RANGES.Year).flatMap((t) => t.label ?? [])
    expect(labels(700)).toEqual(['now', '1 h', '6 h', '1 day', '1 week', '1 month', '1 year'])
    expect(timeTicks(WIDTH, RANGES['10 min']).map((t) => t.label)).toEqual(['now', '10 s', '30 s', '1 min', '3 min', '10 min'])
    expect(labels(300).length).toBeLessThan(10)
    // On a phone, and no line of the first minutes crowds the edge.
    expect(labels(390)).toContain('1 year')
    expect(timeTicks(390, RANGES.Year)).toHaveLength(7)
    expect(labels(300)[0]).toBe('now')
  })

  it('end in a round speed, and never crowd', () => {
    expect(topOf(104, 1)).toBe(250)
    expect(topOf(0, 1)).toBe(1)
    expect(topOf(3000, 1)).toBe(5000)
    const ticks = speedTicks(250, 500)
    expect(ticks[0]).toBe(500)
    expect(ticks[ticks.length - 1]).toBe(0)
    const y = speedScale(250, 500)
    ticks.slice(1).forEach((t, n) => expect(y(t) - y(ticks[n])).toBeGreaterThan(15))
  })
})

describe('the stacked areas', () => {
  const point = (x: number): Point => ({ x, age: 0, drawn: [], own: [] })
  /** The heights in each part of a path. */
  const heights = (path: string) => [...path.matchAll(/([\d.]+) ([\d.]+)/g)].map((m) => Number(m[2]))
  // A square root: of 100, 25 is half way up.
  const y = speedScale(132, 100)

  it('have the whole at its height, and each layer its share of that, going on down behind the ones under it', () => {
    const [low, high] = stackPaths([point(0), point(10)], y, [() => 5, () => 20]).areas
    expect(heights(low)).toEqual([100, 100, 110, 110])
    expect(heights(high)).toEqual([60, 60, 110, 110])
  })

  it('are nothing where nothing is carried, or too little to see', () => {
    expect(heights(stackPaths([point(0)], y, [() => 0, () => 0]).areas[1])).toEqual([110, 110])
    const { areas, seams } = stackPaths([point(0), point(10)], y, [() => 25, () => 0.01])
    const [a, b, c, d] = heights(areas[1])
    expect([d, c]).toEqual([a, b])
    expect(seams).toBe('')
  })

  it('have a line between two only where both are thick, never in a narrow peak', () => {
    const both = [() => 12, () => 13]
    expect(heights(stackPaths([point(0), point(10)], y, both).seams)).toEqual([86, 86])
    // The upper is too thin; and one too little to see between the two is none.
    expect(stackPaths([point(0), point(10)], y, [() => 24, () => 1]).seams).toBe('')
    expect(heights(stackPaths([point(0), point(10)], y, [() => 12, () => 0, () => 13]).seams).slice(0, 2)).toEqual([86, 86])
    // A peak four pixels wide.
    const peak = (p: Point) => (p.x === 2 ? 40 : 8)
    expect(stackPaths([point(0), point(2), point(4)], y, [peak, peak]).seams).toBe('')
  })
})

it('says how long ago in a few words', () => {
  expect([3, 80, 200].map((age) => ago(age, RANGES['10 min']))).toEqual(['3 s ago', '80 s ago', '3 min ago'])
  expect([0, 61, 200, 7200].map((age) => ago(age, RANGES.Day))).toEqual(['Last minute', '1 min ago', '3 min ago', '2 h ago'])
  // A year's edge is seven minutes ago itself.
  expect([0, 100, 480, 7200, 86400 * 5].map((age) => ago(age, RANGES.Year))).toEqual(['Last 10 minutes', 'Last 10 minutes', '15 min ago', '2 h ago', '5 days ago'])
})
