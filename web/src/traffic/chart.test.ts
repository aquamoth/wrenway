import { describe, expect, it } from 'vitest'
import { ago, EDGE, points, RANGES, speedScale, speedTicks, stackPaths, timeScale, timeTicks, topOf, type Point } from './chart'
import { Recording } from './recording'

const START = 1_900_000_000
const WIDTH = 700

/** An hour of 5-minute stretches, ten minutes of 10 seconds, then a second each or as long as `lengths` says, all uneven. */
function recorded(live: number, lengths = [1]) {
  const seconds = [...Array(12).fill(300), ...Array(60).fill(10), ...Array.from({ length: live }, (_, n) => lengths[n % lengths.length])]
  let at = START
  const starts = seconds.map((s) => (at += s) - s)
  const bytes = seconds.map((s, n) => ((n * 7919) % 1000) * 1000 * s)
  return new Recording({ starts, seconds, series: [{ group: null, received_bytes: bytes, sent_bytes: bytes, peak_received_bps: seconds.map(() => 0), peak_sent_bps: seconds.map(() => 0) }] }, false)
}
/** The height of the line at `x`. */
function heightAt(all: Point[], x: number) {
  const n = all.findIndex((p) => p.x >= x)
  const [a, b] = [all[n - 1], all[n]]
  return a.drawn[0].received + ((b.drawn[0].received - a.drawn[0].received) * (x - a.x)) / (b.x - a.x || 1)
}

describe("the live chart's points", () => {
  it('go from the oldest to now, and on past the right edge', () => {
    const recording = recorded(120)
    const now = recording.end! - 2
    const all = points(recording, now, timeScale(WIDTH, RANGES.Hour), RANGES.Hour)
    expect(all.map((p) => p.x)).toEqual(all.map((p) => p.x).sort((a, b) => a - b))
    expect(all[all.length - 1].x).toBeGreaterThan(WIDTH - EDGE.right)
    expect(all.length).toBeGreaterThan(50)
    // Nothing from before the counting started.
    expect(Math.max(...all.map((p) => p.age))).toBeLessThan(now - START)
  })

  it('never bounce: a moment glides along as it ages, without a jump from one frame to the next', () => {
    const recording = recorded(300)
    const begin = recording.end! - 62
    for (const range of ['Hour', 'Year'] as const) {
      const x = timeScale(WIDTH, RANGES[range])
      const was = new Map<number, number>()
      for (let now = begin; now < begin + 60; now += 1 / 30) {
        const all = points(recording, now, x, RANGES[range])
        for (const age of [1, 4, 15, 60, 250, 900]) {
          const height = heightAt(all, x(now - begin + age))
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
    const x = timeScale(WIDTH, RANGES.Hour)
    const was = new Map<number, number>()
    for (let now = begin; now < begin + 60; now += 1 / 30) {
      const all = points(recording, now, x, RANGES.Hour)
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
    const x = timeScale(390, RANGES.Hour)
    const y = speedScale(170, 10e6)
    const begin = recording.end! - 60
    const was = new Map<number, number>()
    for (let now = begin; now < begin + 60 - every - 1; now += 1 / 60) {
      const all = points(recording, now, x, RANGES.Hour)
      for (let moment = Math.ceil(now - 12); moment < now - every / 4; moment += 0.5) {
        const height = y(heightAt(all, x(now - moment)))
        if (was.has(moment)) expect(Math.abs(height - was.get(moment)!)).toBeLessThan(2)
        was.set(moment, height)
      }
    }
  })

  it('are the same slices with the same speeds a moment later', () => {
    const recording = recorded(60)
    const x = timeScale(WIDTH, RANGES.Hour)
    const now = recording.end! - 10
    const own = (at: number) => new Map(points(recording, at, x, RANGES.Hour).filter((p) => p.age > 5).map((p) => [Math.round((at - p.age) * 100), p.own[0].received]))
    const [a, b] = [own(now), own(now + 0.5)]
    const both = [...a.keys()].filter((k) => b.has(k))
    expect(both.length).toBeGreaterThan(50)
    for (const k of both) expect(b.get(k)).toBeCloseTo(a.get(k)!, 6)
  })

  it('open no slice into halves the figures have no detail for', () => {
    const recording = new Recording({ starts: [START], seconds: [3600], series: [{ group: null, received_bytes: [3600], sent_bytes: [0], peak_received_bps: [8], peak_sent_bps: [0] }] }, false)
    const all = points(recording, START + 3600, timeScale(WIDTH, RANGES.Hour), RANGES.Hour)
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

  it('label the times there is room for', () => {
    const labels = (width: number) => timeTicks(width, RANGES.Year).flatMap((t) => t.label ?? [])
    expect(labels(700)).toEqual(['now', '10 s', '1 min', '10 min', '1 h', '6 h', '1 day', '1 week', '1 month', '1 year'])
    expect(labels(300).length).toBeLessThan(10)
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
  expect([3, 200, 7200, 86400 * 5].map(ago)).toEqual(['3 s ago', '3 min ago', '2 h ago', '5 days ago'])
})
